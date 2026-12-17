// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! What the units of a scope pass each other through their imports: the
//! names a value at a sink is traced through.
//!
//! The caller resolves each import between units, as it resolves every
//! module reference; nothing here searches for a file. A unit's exports are
//! traced as its own bindings are, given what the names it imports are
//! traced as, and an export it passes on from another unit, by name or with
//! `export *`, as that unit's. Since a unit's exports can depend on another
//! unit's, and imports can form a cycle, this is repeated over the units
//! until nothing changes. A unit that cannot be read passes nothing on; its
//! own analysis reports why.

use std::collections::{BTreeMap, BTreeSet};

use oxc_allocator::Allocator;
use oxc_ast::ast::{
    Declaration, ExportDefaultDeclarationKind, Expression, ImportDeclarationSpecifier, Program,
    Statement,
};

use crate::binding;
use crate::dom::{Traced, Traces};
use crate::limits::JsAuthoringLimits;
use crate::parse::{self, Reading};
use crate::producer::failure::ProducerFailure;
use crate::producer::report::Reporter;
use crate::producer::unit::AdmittedUnit;
use crate::profile::JsAuthoringProfile;
use crate::syntax::transparent;

/// Given an importing unit's identity and a specifier it imports, the
/// identity of the unit the caller resolves it to, if it resolves it to one.
pub type Resolve<'r> = dyn Fn(&str, &str) -> Option<String> + 'r;

/// One name a unit's imports bind: the local name, the specifier, and the
/// name its module exports it by, `default` for a default import.
struct Imported {
    local: String,
    specifier: String,
    name: String,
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
    /// `export * as exported from`, which passes on no traced name.
    Namespace { exported: String },
}

/// What a unit says of its imports and exports.
struct Module<'u> {
    unit: &'u AdmittedUnit<'u>,
    imported: Vec<Imported>,
    exported: Vec<Exported>,
}

/// The names each unit imports that are traced to explicit authoring, by the
/// unit's identity and then by local name.
pub(crate) fn imported_traces(
    profile: &JsAuthoringProfile,
    units: &[AdmittedUnit<'_>],
    limits: &JsAuthoringLimits,
    resolve: &Resolve<'_>,
) -> Result<BTreeMap<String, BTreeMap<String, Traced>>, ProducerFailure> {
    let modules: Vec<Module<'_>> = units.iter().filter_map(module_of).collect();
    if modules.iter().all(|module| module.imported.is_empty()) {
        return Ok(BTreeMap::new());
    }
    let mut exported: BTreeMap<String, BTreeMap<String, Traced>> = BTreeMap::new();
    loop {
        let mut changed = false;
        for module in &modules {
            let identity = module.unit.snapshot().unit().as_str();
            let imported = imports_of(module, &exported, resolve);
            let own = local_traces(profile, module.unit, &imported, limits)?;
            // A name the unit exports itself, whatever it holds, is the one
            // an import of it reads, not one `export *` passes on.
            let named: BTreeSet<&str> = module
                .exported
                .iter()
                .filter_map(|export| match export {
                    Exported::Local { exported, .. }
                    | Exported::Named { exported, .. }
                    | Exported::Namespace { exported } => Some(exported.as_str()),
                    Exported::All { .. } => None,
                })
                .collect();
            let mut next = BTreeMap::new();
            for export in &module.exported {
                match export {
                    Exported::Local {
                        exported: name,
                        local,
                    } => {
                        if let Some(held) = own.get(local).or_else(|| imported.get(local)) {
                            next.insert(name.clone(), held.clone());
                        }
                    }
                    Exported::Named {
                        exported: name,
                        specifier,
                        name: imported_name,
                    } => {
                        if let Some(held) = resolve(identity, specifier)
                            .and_then(|target| exported.get(&target)?.get(imported_name).cloned())
                        {
                            next.insert(name.clone(), held);
                        }
                    }
                    Exported::All { specifier } => {
                        if let Some(names) =
                            resolve(identity, specifier).and_then(|target| exported.get(&target))
                        {
                            for (name, held) in names {
                                if name != "default" && !named.contains(name.as_str()) {
                                    next.entry(name.clone()).or_insert_with(|| held.clone());
                                }
                            }
                        }
                    }
                    Exported::Namespace { .. } => {}
                }
            }
            if exported.get(identity) != Some(&next) {
                exported.insert(identity.to_owned(), next);
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    Ok(modules
        .iter()
        .map(|module| {
            (
                module.unit.snapshot().unit().as_str().to_owned(),
                imports_of(module, &exported, resolve),
            )
        })
        .filter(|(_, imported)| !imported.is_empty())
        .collect())
}

/// The names `module` imports that are traced, by local name, as far as
/// `exported` says.
fn imports_of(
    module: &Module<'_>,
    exported: &BTreeMap<String, BTreeMap<String, Traced>>,
    resolve: &Resolve<'_>,
) -> BTreeMap<String, Traced> {
    let identity = module.unit.snapshot().unit().as_str();
    module
        .imported
        .iter()
        .filter_map(|import| {
            let target = resolve(identity, &import.specifier)?;
            let held = exported.get(&target)?.get(&import.name)?;
            Some((import.local.clone(), held.clone()))
        })
        .collect()
}

/// What each top-level binding of `unit` is traced as, by name, given what
/// its imported names are traced as.
fn local_traces(
    profile: &JsAuthoringProfile,
    unit: &AdmittedUnit<'_>,
    imported: &BTreeMap<String, Traced>,
    limits: &JsAuthoringLimits,
) -> Result<BTreeMap<String, Traced>, ProducerFailure> {
    let Some(text) = unit.text() else {
        return Ok(BTreeMap::new());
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
        Reading::Rejected(_) => return Ok(BTreeMap::new()),
    };
    let mut reporter = Reporter::new(unit.snapshot().clone(), limits.authoring.diagnostics);
    let intrinsics = binding::scan(parsed.program, profile.binding_set(), &mut reporter)?;
    let scoping = parsed.semantic.scoping();
    let root = scoping.root_scope_id();
    let imported = imported
        .iter()
        .filter_map(|(name, held)| {
            scoping
                .get_binding(root, name.as_str().into())
                .map(|symbol| (symbol, held.clone()))
        })
        .collect();
    let traces = Traces::of(parsed.program, scoping, &intrinsics, &imported);
    Ok(scoping
        .iter_bindings_in(root)
        .filter_map(|symbol| {
            traces
                .get(symbol)
                .map(|held| (scoping.symbol_name(symbol).to_owned(), held.clone()))
        })
        .collect())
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
                            (
                                named.local.name.to_string(),
                                named.imported.name().to_string(),
                            )
                        }
                        ImportDeclarationSpecifier::ImportDefaultSpecifier(default) => {
                            (default.local.name.to_string(), "default".to_owned())
                        }
                        _ => continue,
                    };
                    imported.push(Imported {
                        local,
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
                if let Some(local) = local {
                    exported.push(Exported::Local {
                        exported: "default".to_owned(),
                        local,
                    });
                }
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
    use crate::test_support::{admit, profile};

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

    fn traced(units: &[(&str, &str)]) -> BTreeMap<String, BTreeMap<String, Traced>> {
        let supplied: Vec<(&str, Grammar, &[u8])> = units
            .iter()
            .map(|(unit, text)| (*unit, Grammar::JsModule, text.as_bytes()))
            .collect();
        let admitted = admit(&supplied);
        imported_traces(&profile(), &admitted, &generous(), &by_name).unwrap()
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
    fn an_import_the_caller_does_not_resolve_is_not_traced() {
        let found = traced(&[
            ("shared", SHARED),
            ("app", "import { label } from 'shared'\n"),
        ]);
        assert!(!found.contains_key("app"));
    }
}
