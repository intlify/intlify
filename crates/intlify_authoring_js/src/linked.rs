// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! What the units of a scope pass each other through their imports: the
//! names a value at a sink is traced through, the values given to a message
//! that are strings the code formats, the `mf2` declarations a use may name,
//! and the `const` objects an assembling use may take as its mapping.
//!
//! The caller resolves each import between units, as it resolves every
//! module reference; nothing here searches for a file. A unit's exports hold
//! what its own bindings hold, given what the names it imports hold, and an
//! export it passes on from another unit, by name or with `export *`, holds
//! what that unit's does. Since a unit's exports can depend on another
//! unit's, and imports can form a cycle, what is traced is settled from what
//! all units say of their values at one time, and the rest is repeated over
//! the units until nothing changes. A unit that cannot be read passes nothing
//! on; its own analysis reports why.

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
use crate::follow::{self, Facts, Import, Traces};
use crate::formatted::{self, Held, Others, Use, Uses, UNNAMED};
use crate::limits::JsAuthoringLimits;
use crate::mapping::Survey;
use crate::parse::{self, Parsed, Reading};
use crate::producer::failure::ProducerFailure;
use crate::producer::report::Reporter;
use crate::producer::unit::AdmittedUnit;
use crate::profile::JsAuthoringProfile;
use crate::span::SpanReporter;
use crate::syntax::{is_imported, transparent};

/// The most times each unit is read, taken over all of them, to find what its
/// names hold as far as text is made of it. Only units that import from each
/// other, and those that import from such units, directly or not, may take
/// more than one. Past it nothing is said of any value.
const MOST_READ: usize = 16;

/// Given an importing unit's identity and a specifier it imports, the
/// identity of the unit the caller resolves it to, if it resolves it to one.
pub type Resolve<'r> = dyn Fn(&str, &str) -> Option<String> + 'r;

/// What a unit is told once it was read with others. But for what is traced,
/// that is of the names it imports from them, by local name.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Linked {
    /// What is traced to explicit authoring in the unit, by where each name
    /// and each value of it is, if it was read with others.
    pub(crate) traces: Option<Traces>,
    /// The names a value given to a message is followed through to a string
    /// the code formats, and what else the other units say of the unit's own.
    pub(crate) held: BTreeMap<String, Held>,
    pub(crate) others: Others,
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
/// for all that it exports.
struct Imported {
    local: String,
    specifier: String,
    name: Option<String>,
}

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
    /// Its place among the modules.
    place: usize,
    unit: &'u AdmittedUnit<'u>,
    imported: Vec<Imported>,
    exported: Vec<Exported>,
}

impl<'u> Module<'u> {
    fn identity(&self) -> &'u str {
        self.unit.snapshot().unit().as_str()
    }
}

/// What the names a unit shares with the others are.
struct Names {
    /// Each it imports from one of them, by local name.
    imports: BTreeMap<String, Origin>,
    /// Each it exports.
    exports: BTreeMap<String, Origin>,
}

/// The place among the modules of the one that declares a name, and the name
/// there, or none for all that the module exports.
type Origin = (usize, Option<String>);

/// What the top level of one unit declares that another may import, by
/// binding name, the objects its assembling uses name as their mappings, and
/// what it does with the names it may share.
#[derive(Debug, Default)]
struct Shared {
    /// What the unit says of its values, which may be read through others.
    facts: Facts,
    declarations: BTreeMap<String, Occurrence>,
    mappings: BTreeMap<String, SharedMapping>,
    /// The `const` bindings that only rename an import, by binding name,
    /// with the import's local name: each holds what the import holds.
    renamed_imports: BTreeMap<String, String>,
    uses: Vec<MappingUse>,
    used: BTreeMap<String, Use>,
    /// The names of imports under which it declares a value of its own, which
    /// is what each of them reads.
    hidden: BTreeSet<String>,
    /// The methods it has of its own, and the specifiers of what it loads
    /// when that is used.
    methods: BTreeSet<String>,
    loaded: BTreeSet<String>,
}

/// The object an assembling use names as its mapping.
#[derive(Debug)]
enum MappingUse {
    /// One a `const` binding of the unit holds, by where it is written.
    Own((u32, u32)),
    /// One an import of the unit names, by the import's local name.
    Import(String),
}

/// What each of `units` is told of the others, by its identity. A unit is read
/// alone when it is the only one.
pub(crate) fn linked(
    profile: &JsAuthoringProfile,
    units: &[AdmittedUnit<'_>],
    limits: &JsAuthoringLimits,
    resolve: &Resolve<'_>,
) -> Result<BTreeMap<String, Linked>, ProducerFailure> {
    let modules = units.iter().filter_map(module_of).enumerate();
    let mut modules: Vec<Module<'_>> = modules
        .map(|(place, module)| Module { place, ..module })
        .collect();
    if units.len() < 2 {
        return Ok(BTreeMap::new());
    }
    let mut shared = BTreeMap::new();
    for module in &mut modules {
        let own = local_shared(profile, module.unit, limits)?;
        let imported = &mut module.imported;
        imported.retain(|import| !own.hidden.contains(&import.local));
        shared.insert(module.identity(), own);
    }
    let names = names(&modules, resolve);
    let facts = modules.iter();
    let facts = facts.map(|module| &shared[module.identity()].facts);
    let traces = follow::traces(&facts.collect::<Vec<_>>(), imports(&names));
    // What a unit declares does not depend on what it imports, so a unit is
    // asked for it twice at most, and only where units import from each other.
    let none = |_: BTreeMap<String, Occurrence>| None;
    let declarations = settle(&modules, &names, none, |module, _| {
        Ok(shared[module.identity()].declarations.clone())
    })?;
    let mappings = settle(
        &modules,
        &names,
        |_: BTreeMap<String, SharedMapping>| None,
        |module, imported| {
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
    let mut others = others(&modules, &names, &shared, resolve);
    let exports = |exports| Some(Held::object(exports));
    let mut left = MOST_READ * modules.len();
    let mut is_whole = modules.len() == units.len();
    let held = settle(&modules, &names, exports, |module, imported| {
        let others = &others[module.place];
        let mut held = None;
        // Once nothing will be said, no more is read.
        if left > 0 && is_whole {
            left -= 1;
            held = reading(profile, module.unit, limits, |parsed, intrinsics, _, _| {
                Ok(formatted::exported(parsed, intrinsics, imported, others))
            })?;
        }
        is_whole &= held.is_some();
        Ok(held.unwrap_or_default())
    })?;
    // A value given to a message is followed through all of the units, so
    // nothing is said of any while one of them cannot be read, or what its
    // names hold is not found out in time.
    for others in &mut others {
        others.is_whole = is_whole;
    }
    let said = traces.into_iter().zip(held).zip(others);
    let said = said.zip(declarations.into_iter().zip(mappings));
    let mut linked: BTreeMap<String, Linked> = modules
        .iter()
        .zip(said)
        .map(
            |(module, (((traces, held), others), (declarations, mappings)))| {
                let linked = Linked {
                    traces: Some(traces),
                    held,
                    others,
                    declarations,
                    mappings,
                    used_objects: BTreeSet::new(),
                };
                (module.identity().to_owned(), linked)
            },
        )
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
    Ok(linked)
}

/// What each name the units import and export is, for each of `modules`.
///
/// Each is resolved as ES resolves one, to the binding of the unit that
/// declares it: a name the unit exports itself, whatever it holds, comes
/// before `export *`, a cycle resolves to nothing, and a name that `export *`
/// passes on from two different bindings is ambiguous and resolves to
/// nothing. That depends on the units' statements alone, so it is done once.
fn names(modules: &[Module<'_>], resolve: &Resolve<'_>) -> Vec<Names> {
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
    let names = modules.iter().map(|module| {
        let unit = module.identity();
        let imports = module.imported.iter().filter_map(|import| {
            let target = resolve(unit, &import.specifier)?;
            let origin = found(&target, import.name.as_deref())?;
            Some((import.local.clone(), origin))
        });
        let exports = exported_names(&index, resolve, unit, &mut BTreeSet::new());
        Names {
            imports: imports.collect(),
            exports: exports
                .into_iter()
                .filter_map(|name| found(unit, Some(&name)).map(|origin| (name, origin)))
                .collect(),
        }
    });
    names.collect()
}

/// What those of `names` are that one unit imports and another declares.
fn imports(names: &[Names]) -> impl Iterator<Item = Import<'_>> {
    names.iter().enumerate().flat_map(|(by, names)| {
        let imports = names.imports.iter();
        imports.filter_map(move |(local, (from, name))| {
            let (from, name) = (*from, name.as_deref()?);
            Some(Import {
                by,
                local,
                from,
                name,
            })
        })
    })
}

/// What each of `modules` has to know of the others beside what the names it
/// imports, `names`, hold: what they do with those it exports, and the
/// methods any of them has of its own.
fn others(
    modules: &[Module<'_>],
    names: &[Names],
    shared: &BTreeMap<&str, Shared>,
    resolve: &Resolve<'_>,
) -> Vec<Others> {
    let methods = shared.values().flat_map(|shared| &shared.methods);
    let all = Others {
        methods: methods.cloned().collect(),
        ..Others::default()
    };
    let mut others = vec![all; modules.len()];
    let places = modules
        .iter()
        .map(|module| (module.identity(), module.place));
    let places: BTreeMap<&str, usize> = places.collect();
    // The units all exports of which something has at once, and may change
    // what they hold by.
    let mut whole = Vec::new();
    for (of, name) in names.iter().flat_map(|names| names.exports.values()) {
        if let Some(name) = name {
            others[*of].used.entry(name.clone()).or_default().export();
        }
    }
    for module in modules {
        let shared = &shared[module.identity()];
        for (local, (of, name)) in &names[module.place].imports {
            match (name, shared.used.get(local)) {
                (Some(name), Some(used)) => {
                    others[*of].used.entry(name.clone()).or_default().join(used);
                }
                (Some(_), None) => {}
                (None, _) => whole.push(*of),
            }
        }
        let loaded = shared.loaded.iter();
        let loaded = loaded.filter_map(|specifier| resolve(module.identity(), specifier));
        whole.extend(loaded.filter_map(|unit| places.get(unit.as_str()).copied()));
    }
    let mut seen = BTreeSet::new();
    while let Some(unit) = whole.pop() {
        if !seen.insert(unit) {
            continue;
        }
        for (of, name) in names[unit].exports.values() {
            match name {
                Some(name) => others[*of].used.entry(name.clone()).or_default().share(),
                None => whole.push(*of),
            }
        }
    }
    others
}

/// What the names each of `modules` imports, `names`, hold, by local name,
/// given what `own` says the top-level bindings of a unit hold when the names
/// it imports hold what those of the units it imports from do, and what `all`
/// says a name holds that is all of what a unit exports. `own` is asked of a
/// unit after those it imports from, and again while its imports change, as
/// they may where units import from each other.
fn settle<V: Clone + PartialEq>(
    modules: &[Module<'_>],
    names: &[Names],
    all: impl Fn(BTreeMap<String, V>) -> Option<V>,
    mut own: impl FnMut(
        &Module<'_>,
        &BTreeMap<String, V>,
    ) -> Result<BTreeMap<String, V>, ProducerFailure>,
) -> Result<Vec<BTreeMap<String, V>>, ProducerFailure> {
    let named = |held: &[BTreeMap<String, V>], (unit, name): &Origin| {
        held[*unit].get(name.as_ref()?).cloned()
    };
    let imported = |held: &[BTreeMap<String, V>], module: &Module<'_>| -> BTreeMap<String, V> {
        let imports = names[module.place].imports.iter();
        let imports = imports.filter_map(|(local, origin)| {
            let value = if origin.1.is_some() {
                named(held, origin)?
            } else {
                let exports = names[origin.0].exports.iter();
                let exports =
                    exports.filter_map(|(name, of)| Some((name.clone(), named(held, of)?)));
                all(exports.collect())?
            };
            Some((local.clone(), value))
        });
        imports.collect()
    };
    let mut held = vec![BTreeMap::new(); modules.len()];
    let mut given: Vec<Option<BTreeMap<String, V>>> = vec![None; modules.len()];
    let order = importing_last(names);
    loop {
        let mut changed = false;
        for module in order.iter().map(|place| &modules[*place]) {
            let next = imported(&held, module);
            if given[module.place].as_ref() != Some(&next) {
                held[module.place] = own(module, &next)?;
                given[module.place] = Some(next);
                changed = true;
            }
        }
        if !changed {
            return Ok(given.into_iter().map(Option::unwrap_or_default).collect());
        }
    }
}

/// The places of the units whose imports are `names`, each after those of the
/// units it imports from, but for units that import from each other.
fn importing_last(names: &[Names]) -> Vec<usize> {
    let mut order = Vec::new();
    let mut seen = BTreeSet::new();
    let places = (0..names.len()).rev();
    let mut next: Vec<(usize, bool)> = places.map(|place| (place, false)).collect();
    while let Some((place, is_after)) = next.pop() {
        if is_after {
            order.push(place);
        } else if seen.insert(place) {
            next.push((place, true));
            for (of, name) in names[place].imports.values() {
                next.push((*of, false));
                if name.is_none() {
                    let exports = names[*of].exports.values();
                    next.extend(exports.map(|(of, _)| (*of, false)));
                }
            }
        }
    }
    order
}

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

/// Resolve the export `name` of `unit`, or without a name all that it
/// exports, to the binding it names, as ES resolves an export; `seen` holds
/// the exports already asked for, so a cycle resolves to nothing.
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
        return Resolution::Found((module.place, None));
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
                    None => Resolution::Found((module.place, Some(local.clone()))),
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
    let name = unit.snapshot().unit();
    let read = || {
        let allocator = Allocator::default();
        let parsed = match parse::read(&allocator, text, unit.grammar(), limits, name, &|| false)? {
            Reading::Accepted(parsed) => parsed,
            Reading::Rejected(_) => return Ok(T::default()),
        };
        let mut reporter = Reporter::new(unit.snapshot().clone(), limits.authoring.diagnostics);
        let intrinsics = binding::scan(parsed.program, profile.binding_set(), &mut reporter)?;
        read(&parsed, &intrinsics, &reporter, text)
    };
    read().map_err(|failure: ProducerFailure| failure.in_unit(name))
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
///
/// What the unit says of its values, and what it does with its names, is noted
/// here too.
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
            let uses = Uses::of(parsed.program, scoping);
            let mut shared = Shared {
                facts: follow::facts(parsed, intrinsics),
                used: uses.top_level(scoping),
                methods: uses.methods,
                loaded: uses.loaded,
                ..Shared::default()
            };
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
            let bound = scoping.iter_bindings_in(root);
            let bound =
                bound.filter(|symbol| scoping.symbol_flags(*symbol).contains(SymbolFlags::Import));
            let (imports, hidden): (BTreeSet<SymbolId>, BTreeSet<SymbolId>) =
                bound.partition(|symbol| is_imported(*symbol, scoping));
            let names = hidden.iter().map(|symbol| scoping.symbol_name(*symbol));
            shared.hidden = names.map(str::to_owned).collect();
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
        place: 0,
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
mod before;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::follow::Traced;
    use crate::formatted::tests::{unsettled, warned_with};
    use crate::grammar::Grammar;
    use crate::limits::tests::generous;
    use crate::test_support::{admit, nodes_profile, parse, profile};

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
            .map(|(unit, text)| (*unit, Grammar::TsModule, text.as_bytes()))
            .collect();
        let admitted = admit(&supplied);
        linked(profile, &admitted, &generous(), &by_name).unwrap()
    }

    fn linked_units(units: &[(&str, &str)]) -> BTreeMap<String, Linked> {
        linked_under(&profile(), units)
    }

    /// What the names that each of `units` imports are traced as, by the unit,
    /// for those that are.
    fn traced(units: &[(&str, &str)]) -> BTreeMap<String, BTreeMap<String, Traced>> {
        let mut found = BTreeMap::new();
        let linked = linked_units(units);
        for (unit, text) in units {
            let allocator = Allocator::default();
            let parsed = parse(&allocator, text, Grammar::TsModule);
            let scoping = parsed.semantic.scoping();
            let traces = linked[*unit].traces.as_ref().unwrap();
            let imported = scoping
                .iter_bindings_in(scoping.root_scope_id())
                .filter(|symbol| scoping.symbol_flags(*symbol).contains(SymbolFlags::Import));
            let imported: BTreeMap<String, Traced> = imported
                .filter_map(|symbol| {
                    let held = traces.at(scoping.symbol_span(symbol).start)?;
                    Some((scoping.symbol_name(symbol).to_owned(), held.clone()))
                })
                .collect();
            if !imported.is_empty() {
                found.insert((*unit).to_owned(), imported);
            }
        }
        found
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
                    BTreeMap::from([("save".to_owned(), Traced::Value)]).into()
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

    /// A unit that gives a message each of `values`, after `before`.
    fn giving(before: &str, values: &[&str]) -> String {
        let uses = values
            .iter()
            .map(|value| format!("intent('{{$v}}', {{ v: {value} }})\n"));
        format!(
            "import {{ intent }} from 'fixture-authoring'\n{before}\n{}",
            uses.collect::<String>()
        )
    }

    /// The parameters of `app`, read with the others as `linked`, that are
    /// given a string the code formats, each with the string.
    fn warned_in(linked: &Linked, app: &str) -> Vec<(String, String)> {
        warned_with(Grammar::JsModule, app, &linked.held, &linked.others)
    }

    /// Which of `values`, that a unit gives a message after `before`, are
    /// strings the code formats when it is read with `units`.
    fn formatted<'v>(units: &[(&str, &str)], before: &str, values: &[&'v str]) -> Vec<&'v str> {
        let app = giving(before, values);
        let mut all = units.to_vec();
        all.push(("app", &app));
        let found = warned_in(&linked_units(&all)["app"], &app);
        let is_found = |value: &&str| found.contains(&("v".to_owned(), (*value).to_owned()));
        values.iter().copied().filter(is_found).collect()
    }

    /// A unit whose names give a string the code formats, each in a way of
    /// its own.
    const FORMAT: &str = "export const price = (n) => n.toFixed(2)\n\
                          export const zero = price(0)\n\
                          export const fmt = { price, zero, plain: 1 }\n\
                          export const round = (n) => Math.round(n)\n\
                          export default (n) => price(n)\n";

    #[test]
    fn a_value_is_followed_through_the_units_it_is_imported_from() {
        assert_eq!(
            formatted(
                &[
                    ("format", FORMAT),
                    (
                        "index",
                        "import { type Price, price, round } from './format'\n\
                         export * from './format'\n\
                         export function amount(n) { return `$${price(n)}` }\n\
                         export const total = (n) => round(n)\n\
                         export const { zero: none } = { zero: price(0) }\n",
                    ),
                ],
                "import { price as cost, zero, amount, total, round, none } from './index'",
                &[
                    "cost(1)",
                    "zero",
                    "amount(1)",
                    "none",
                    "total(1)",
                    "round(1)",
                    "cost"
                ],
            ),
            ["cost(1)", "zero", "amount(1)", "none"]
        );
    }

    #[test]
    fn what_a_unit_exports_by_default_without_a_name_is_followed() {
        for (format, given) in [
            (FORMAT, "usd(1)"),
            ("export default (0).toFixed(2)\n", "usd"),
            (
                "export default { price: (n) => n.toFixed(2) }\n",
                "usd.price(1)",
            ),
            (
                "export default function (n) { return n.toFixed(2) }\n",
                "usd(1)",
            ),
            (
                "export default function price(n) { return n.toFixed(2) }\n",
                "usd(1)",
            ),
        ] {
            let again = given.replace("usd", "money");
            assert_eq!(
                formatted(
                    &[
                        ("format", format),
                        ("again", "export { default as money } from './format'\n"),
                    ],
                    "import usd from './format'\nimport { money } from './again'",
                    &[given, &again],
                ),
                [given, &again],
                "{format}"
            );
        }
    }

    #[test]
    fn a_namespace_has_what_its_unit_exports() {
        for (index, before) in [
            ("", "import * as f from './format'"),
            (
                "export * from './format'\nexport { default } from './format'\n",
                "import * as f from './index'",
            ),
            (
                "export * as f from './format'\n",
                "import { f } from './index'",
            ),
            (
                "import * as f from './format'\nexport { f }\n",
                "import { f } from './index'",
            ),
        ] {
            assert_eq!(
                formatted(
                    &[("format", FORMAT), ("index", index)],
                    before,
                    &[
                        "f.price(1)",
                        "f.zero",
                        "f.default(1)",
                        // What is inside another is not followed.
                        "f.fmt.zero",
                        "f.round(1)",
                        "f.none",
                        "f"
                    ],
                ),
                ["f.price(1)", "f.zero", "f.default(1)"],
                "{before}"
            );
        }
    }

    #[test]
    fn the_functions_of_an_object_are_followed_with_it() {
        assert_eq!(
            formatted(
                &[
                    ("format", FORMAT),
                    (
                        "index",
                        "import { fmt } from './format'\nexport { fmt as money }\nexport const { price: cost } = fmt\nexport const text = (n) => fmt.price(n)\n",
                    ),
                ],
                "import { money, cost, text } from './index'",
                &[
                    "money.price(1)",
                    "cost(1)",
                    "text(1)",
                    "money.plain",
                    // A unit whose import is not resolved may change it.
                    "money.zero",
                ],
            ),
            ["money.price(1)", "cost(1)", "text(1)"]
        );
        let app = "export const cells = [low.toFixed(2)]\nexport const cell = { text: low.toFixed(2) }\nconst own = { text: low.toFixed(2) }\nexport default { text: low.toFixed(2) }";
        assert_eq!(
            formatted(
                &[("other", "export const point = 1\n")],
                app,
                &["cells[0]", "cell.text", "own.text"],
            ),
            ["own.text"]
        );
    }

    #[test]
    fn a_function_another_unit_may_replace_is_not_followed() {
        let format = "export const fmt = { price: (n) => n.toFixed(2), none: 1 }\nexport default { price: (n) => n.toFixed(2) }\nexport const price = (n) => n.toFixed(2)\n";
        let values = ["fmt.price(1)", "money.price(1)", "price(1)"];
        let given = |other: &str| {
            let units = [
                ("format", format),
                (
                    "index",
                    "export * from './format'\nexport * as all from './format'\n",
                ),
                ("other", other),
            ];
            formatted(
                &units,
                "import money, { fmt, price } from './format'",
                &values,
            )
        };
        for other in [
            "",
            "import money, { fmt } from './format'\nprint(fmt.price(1), money.price(1))\n",
            "import { fmt } from './format'\nconst fmts = { fmt: 1 }\n",
            "import './format'\nimport { all } from 'other'\n",
            "await import(name)\n",
        ] {
            assert_eq!(given(other), values, "{other}");
        }
        for (other, left) in [
            (
                "import { fmt } from './format'\nfmt.price = name\n",
                &["money.price(1)", "price(1)"][..],
            ),
            (
                "import { fmt } from './index'\nprint(fmt)\n",
                &["money.price(1)", "price(1)"][..],
            ),
            (
                "import { fmt } from './format'\nfmt.none()\n",
                &["money.price(1)", "price(1)"][..],
            ),
            (
                "import money from './format'\nmoney.price = name\n",
                &["fmt.price(1)", "price(1)"][..],
            ),
            // All of them at once.
            (
                "import * as all from './format'\nprint(all)\n",
                &["price(1)"][..],
            ),
            (
                "import { all } from './index'\nprint(all)\n",
                &["price(1)"][..],
            ),
            (
                "import * as index from './index'\nprint(index)\n",
                &["price(1)"][..],
            ),
            ("const all = await import('./format')\n", &["price(1)"][..]),
        ] {
            assert_eq!(given(other), left, "{other}");
        }
    }

    #[test]
    fn a_method_another_unit_has_of_its_own_is_not_known_by_its_name() {
        let given = |other: &str| {
            let values = ["money.toFixed(2)", "money.toPrecision(2)"];
            formatted(&[("other", other)], "", &values)
        };
        assert_eq!(
            given("export class Money { toFixed() { return this.name } }\n"),
            ["money.toPrecision(2)"]
        );
        assert_eq!(
            given("export const money = { toFixed: '2' }\n"),
            ["money.toFixed(2)", "money.toPrecision(2)"]
        );
    }

    #[test]
    fn a_name_its_unit_gives_something_else_is_not_followed() {
        let units = [(
            "labels",
            "export let shown = (0).toFixed(2)\n\
             export let same = (0).toFixed(2)\n\
             export const rename = (to) => { shown = to }\n",
        )];
        let before = "import { shown, same } from './labels'";
        let values = ["shown", "same"];
        assert_eq!(formatted(&units, before, &values), ["same"]);
    }

    #[test]
    fn units_whose_values_are_made_of_each_other_end() {
        let units = [
            (
                "a",
                "import * as b from './b'\nexport * as self from './a'\nexport const price = (n) => b.cents(n)\nexport const none = (n) => b.none(n)\nexport const next = () => b.next\n",
            ),
            (
                "b",
                "import * as a from './a'\nexport const cents = (n) => n.toFixed(2)\nexport const none = (n) => a.none(n)\nexport const next = () => a.next\n",
            ),
            ("c", "import { c } from './d'\nexport { c }\n"),
            ("d", "import { c } from './c'\nexport { c }\n"),
        ];
        assert_eq!(
            formatted(
                &units,
                "import * as a from './a'\nimport { c } from './c'",
                &[
                    "a.price(1)",
                    "a.none(1)",
                    "a.next()()(1)",
                    "c(1)",
                    "c.toFixed(2)"
                ],
            ),
            ["a.price(1)", "c.toFixed(2)"]
        );
    }

    #[test]
    fn nothing_is_said_when_what_the_units_hold_is_not_found_in_time() {
        // Each unit passes on what the other does, from the last to the first.
        let unit = |own: usize, most: usize, last: &str| {
            let names = (own..most).step_by(2);
            let names = names.map(|at| {
                let from = at + 1;
                let other = if own == 0 { "b" } else { "a" };
                format!(
                    "import {{ x{from} }} from './{other}'\nexport const x{at} = () => x{from}()\n"
                )
            });
            let last = format!("export const x{most} = () => ({last})\n");
            let last = if most % 2 == own { last } else { String::new() };
            names.collect::<String>() + &last
        };
        let first = "import { x0 } from './a'\n\
                     export const first = x0().map((n) => n.toFixed(2))[0]\n";
        let given = |most: usize, last: &str| {
            let (a, b) = (unit(0, most, last), unit(1, most, last));
            formatted(
                &[("a", &a), ("b", &b), ("c", first)],
                "import { x0 } from './a'\nimport { first } from './c'",
                &["x0()", "first", "(0).toFixed(1)"],
            )
        };
        let shown = "(0).toFixed(2)";
        let list = "[1].map((n) => n)";
        let own = "{ map: () => [42] }";
        assert_eq!(given(10, shown), ["x0()", "first", "(0).toFixed(1)"]);
        assert_eq!(given(10, list), ["first", "(0).toFixed(1)"]);
        assert_eq!(given(10, own), ["(0).toFixed(1)"]);
        for last in [shown, list, own] {
            assert_eq!(given(200, last), [""; 0]);
        }
    }

    #[test]
    fn what_a_unit_exports_is_known_however_deep_it_is_made() {
        // Nothing but `math` says that its `toFixed` gives a number.
        let math = "export const toFixed = (value, digits) => Number(value.toFixed(digits))\n";
        let page = |parts: &[String]| {
            format!(
                "import * as math from './math'\nimport {{ price }} from './price'\n{}\
                 export const total = (n) => math.toFixed(n, 2)\n\
                 export const shown = (n) => price(n)\n\
                 export default (rows) => part0(rows)\n",
                parts.concat()
            )
        };
        let part = |at: usize| {
            format!(
                "function part{at}(rows) {{\n  let html = ''\n  for (const row of rows) html += part{}(row)\n  return '<div>' + html + '</div>'\n}}\n",
                at + 1
            )
        };
        for most in [1, 6, 50] {
            let last = format!("function part{most}(row) {{ return price(row.price) }}\n");
            let mut parts: Vec<String> = (0..most).map(part).chain([last]).collect();
            for _ in 0..2 {
                let page = page(&parts);
                let units = [
                    ("price", "export const price = (n) => n.toFixed(2)\n"),
                    ("math", math),
                    ("page", &page),
                ];
                let given = formatted(
                    &units,
                    "import page, { total, shown } from './page'",
                    &["page(rows)", "shown(1)", "total(1)"],
                );
                assert_eq!(given, ["page(rows)", "shown(1)"], "{most}");
                parts.reverse();
            }
        }
    }

    #[test]
    fn a_value_is_followed_through_all_the_units_that_pass_it_on() {
        // Each unit has a function of its own, and passes on those of all of
        // the units after it.
        let most = 40;
        let unit = |at: usize| {
            let passed_on = (at + 1..=most).map(|name| {
                let from = at + 1;
                format!(
                    "import {{ x{name} as y{name} }} from './u{from}'\nexport const x{name} = (n) => y{name}(n)\n"
                )
            });
            passed_on.collect::<String>() + &format!("export const x{at} = (n) => n.toFixed(2)\n")
        };
        let units: Vec<_> = (0..=most).map(|at| (format!("u{at}"), unit(at))).collect();
        let units = units
            .iter()
            .map(|(name, text)| (name.as_str(), text.as_str()));
        let given = formatted(
            &units.collect::<Vec<_>>(),
            "import { x0, x20, x40 } from './u0'",
            &["x0(1)", "x20(1)", "x40(1)", "x40"],
        );
        assert_eq!(given, ["x0(1)", "x20(1)", "x40(1)"]);
    }

    #[test]
    fn nothing_is_said_while_the_names_of_a_unit_do_not_settle() {
        let given = |names: &str| {
            let names = format!("{names}export {{ last, shown }}\nexport default () => shown()\n");
            formatted(
                &[("names", &names)],
                "import all, { last, shown } from './names'",
                &["last()", "shown()", "all()", "(1).toFixed(2)"],
            )
            .len()
        };
        assert_eq!(given(&unsettled()), 0);
        assert_eq!(given(&unsettled().replace("a2: '', ", "")), 4);
    }

    #[test]
    fn a_name_two_units_pass_on_is_followed_only_when_it_is_one_binding() {
        let followed = |second: &str| {
            let units = [
                ("format", FORMAT),
                (
                    "one",
                    "export * as f from './format'\nexport { price } from './format'\n",
                ),
                ("two", second),
                ("index", "export * from './one'\nexport * from './two'\n"),
            ];
            formatted(
                &units,
                "import { f, price } from './index'",
                &["f.price(1)", "price(1)"],
            )
        };
        assert_eq!(
            followed("export * as f from './format'\nexport { price } from './format'\n"),
            ["f.price(1)", "price(1)"]
        );
        assert_eq!(followed("export const f = 1\n"), ["price(1)"]);
        assert_eq!(followed("export const price = 1\n"), ["f.price(1)"]);
        assert_eq!(followed(""), ["f.price(1)", "price(1)"]);
    }

    #[test]
    fn nothing_is_said_while_a_unit_cannot_be_read() {
        // It may have a method of its own.
        let given = |other: &str| formatted(&[("other", other)], "", &["(0).toFixed(2)"]);
        assert_eq!(given("const half = 1"), ["(0).toFixed(2)"]);
        assert_eq!(given("const half = ("), [""; 0]);
        assert_eq!(given("const half = 1\nconst half = 2"), [""; 0]);
    }

    #[test]
    fn no_more_is_read_once_nothing_will_be_said() {
        let app = giving("import { price } from './format'", &["price(1)"]);
        let held = |first: &str| {
            let units = [("a", first), ("app", &app), ("format", FORMAT)];
            linked_units(&units)["app"].held.len()
        };
        assert_eq!(held("const half = 1"), 1);
        assert_eq!(held("const half = ("), 0);
        assert_eq!(held(&unsettled()), 0);
    }

    #[test]
    fn a_unit_is_read_alone_when_it_is_the_only_one() {
        assert!(linked_units(&[("format", FORMAT)]).is_empty());
        assert_eq!(
            linked_units(&[("format", FORMAT), ("a", "export const a = 1\n")]).len(),
            2
        );
    }

    #[test]
    fn a_name_may_be_traced_and_another_formatted_in_one_unit() {
        let shared = "import { intent } from 'fixture-authoring'\n\
                      export const label = () => intent('Hi')\n\
                      export const price = (n) => n.toFixed(2)\n";
        let app = giving(
            "import { label, price } from './shared'",
            &["label()", "price(1)"],
        );
        let units = [("shared", shared), ("app", app.as_str())];
        assert_eq!(
            traced(&units)["app"],
            BTreeMap::from([("label".to_owned(), Traced::Function)])
        );
        assert_eq!(warned_in(&linked_units(&units)["app"], &app).len(), 1);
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

    /// The names of `units` in the order they are read in.
    fn read(units: &[(&str, &str)]) -> Vec<String> {
        let supplied = units.iter();
        let supplied = supplied.map(|(unit, text)| (*unit, Grammar::TsModule, text.as_bytes()));
        let admitted = admit(&supplied.collect::<Vec<_>>());
        let modules = admitted.iter().filter_map(module_of).enumerate();
        let modules = modules.map(|(place, module)| Module { place, ..module });
        let modules: Vec<Module<'_>> = modules.collect();
        let order = importing_last(&names(&modules, &by_name));
        let order = order.iter().map(|place| modules[*place].identity());
        order.map(str::to_owned).collect()
    }

    #[test]
    fn a_unit_is_read_after_those_it_imports_from() {
        let units = [
            ("a", "import { one } from './b'\n"),
            (
                "b",
                "import * as all from './c'\nexport const one = all.two\n",
            ),
            // It passes on what it does not import.
            ("c", "export { two } from './d'\n"),
            ("d", "export const two = 2\n"),
        ];
        assert_eq!(read(&units), ["d", "c", "b", "a"]);
    }

    #[test]
    fn units_that_import_from_each_other_are_read_one_by_one() {
        let units = [
            ("a", "import { b } from './b'\nexport const a = 1\n"),
            ("b", "import { a } from './a'\nexport const b = 1\n"),
            ("c", "import { a } from './a'\nimport * as own from './c'\n"),
        ];
        assert_eq!(read(&units), ["b", "a", "c"]);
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
    fn a_default_without_a_name_is_not_traced() {
        for default in [
            "intent('Hi')",
            "() => intent('Hi')",
            "function () { return intent('Hi') }",
            "{ save: intent('Save') }",
        ] {
            let shared =
                format!("import {{ intent }} from 'fixture-authoring'\nexport default {default}\n");
            let found = traced(&[
                ("shared", &shared),
                ("app", "import shown from './shared'\n"),
            ]);
            assert!(found.is_empty(), "{default}: {found:?}");
        }
    }

    #[test]
    fn all_that_a_unit_exports_is_not_traced() {
        let found = traced(&[
            ("shared", SHARED),
            ("app", "import * as all from './shared'\n"),
        ]);
        assert!(found.is_empty(), "{found:?}");
    }

    #[test]
    fn a_name_is_traced_through_any_number_of_units() {
        let mut units: Vec<(String, String)> = (0..60)
            .map(|place| {
                let next = place + 1;
                let text = format!(
                    "import {{ label as next }} from './u{next}'\nexport function label() {{ return next() }}\n"
                );
                (format!("u{place}"), text)
            })
            .collect();
        units.push(("u60".to_owned(), SHARED.to_owned()));
        let units: Vec<(&str, &str)> = units
            .iter()
            .map(|(unit, text)| (unit.as_str(), text.as_str()))
            .collect();
        assert_eq!(traced(&units)["u0"]["next"], Traced::Function);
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
        assert!(found["app"].declarations.is_empty(), "{found:?}");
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
        assert!(found["elements"].used_objects.is_empty(), "{found:?}");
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
