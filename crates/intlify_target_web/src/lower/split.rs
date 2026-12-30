// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! Splitting a unit's top level between what stays as written and what
//! moves into the application factory.
//!
//! Only the declarations that need a Localizer move, and [`refusals`] leaves
//! none whose evaluation runs application code, so that evaluating one for each
//! instance changes nothing the module does. Everything else stays where it is
//! written and is evaluated once, with the module, and nothing of it needs a
//! Localizer.
//!
//! An import of a name that needs a Localizer becomes a namespace import of
//! its module, and each read of the name, a read from the instance of that
//! module for the same Localizer, made when the read is evaluated and called
//! without a receiver. The factory returns the module's exports that need a
//! Localizer; those it passes on from another unit are getters that read
//! that unit's instance in the same way.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::ops::Range;

use oxc_ast::ast::{
    Class, Declaration, ExportDefaultDeclarationKind, Expression, ImportDeclaration,
    ImportDeclarationSpecifier, Program, Statement,
};
use oxc_ast::AstKind;
use oxc_semantic::Semantic;
use oxc_span::{GetSpan, Span};

use super::edit::{Edit, Part};
use super::map::{Export, ImportBinding, Links, StatementKind, UnitMap, DEFAULT};
use super::top::refusals;
use super::{unwrapped, Calls, LoweringFailure, Names, Site};

/// The name the lowered module exports its factory by, which no application
/// writes.
pub(super) const FACTORY: &str = "__intlifyFactory";

/// Where a top-level statement goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Placement {
    /// It stays where it is written.
    Stay,
    /// It moves into the factory.
    Move,
    /// It is removed: an intrinsic import, an export whose every name the
    /// factory returns, or a signature of a function that moves.
    Remove,
}

/// How a unit's top level is split.
pub(super) struct Split {
    /// Where each statement goes.
    pub(super) placements: Vec<Placement>,
    /// The edits besides the sites': removed `export` keywords, rewritten
    /// imports and exports, and reads of imported names that need a
    /// Localizer.
    pub(super) edits: Vec<Edit>,
    /// What the factory returns: one property for each export that needs a
    /// Localizer, in the order of the exports.
    pub(super) returned: Vec<String>,
    /// Each `mf2` declaration of another unit that an import names, which
    /// the factory binds to its handle: the import's local name, and the
    /// handle, in the order of the imports.
    pub(super) bound: Vec<(String, usize)>,
    /// Whether the module has a factory: where something moves into it or is
    /// returned, and where `export *` would give on the one of another unit,
    /// which returns what that unit exports.
    pub(super) factory: bool,
}

/// What splitting reads of the unit.
pub(super) struct Unit<'s, 'a> {
    pub(super) source: &'s str,
    pub(super) program: &'s Program<'a>,
    pub(super) semantic: &'s Semantic<'a>,
    pub(super) map: &'s UnitMap,
    pub(super) links: &'s Links,
    pub(super) modules: &'s [&'s str],
    pub(super) sites: &'s [Site],
    pub(super) calls: &'s Calls,
}

/// Split the unit's top level, reading imported names through `binding`.
pub(super) fn split(
    unit: &Unit<'_, '_>,
    binding: &str,
    names: &mut Names,
) -> Result<Split, LoweringFailure> {
    let Unit {
        source,
        program,
        map,
        links,
        modules,
        ..
    } = *unit;
    let reaching = links.imported_locals(map);
    let needs = map.needing(&reaching);
    let needing = map.needing_names(&reaching);
    // A declaration of another unit is bound to its handle in the factory,
    // not read from that unit's instance.
    let imported: BTreeSet<String> = reaching
        .iter()
        .filter(|local| !links.declarations.contains_key(*local))
        .cloned()
        .collect();
    if let Some(first) = refusals(unit, &needs, &needing).into_iter().next() {
        return Err(first.into());
    }
    let mut splitter = Splitter {
        unit,
        binding,
        imported: &imported,
        needing: &needing,
        namespaces: BTreeMap::new(),
        edits: Vec::new(),
        returned: Vec::new(),
        default_name: None,
    };
    splitter.name_namespaces(names);
    let mut placements = Vec::with_capacity(program.body.len());
    for (index, statement) in program.body.iter().enumerate() {
        let facts = &map.statements[index];
        let placement = match facts.kind {
            StatementKind::Import => {
                let Statement::ImportDeclaration(import) = statement else {
                    unreachable!("an import is an import declaration");
                };
                if modules.contains(&import.source.value.as_str()) {
                    Placement::Remove
                } else {
                    splitter.import(import);
                    Placement::Stay
                }
            }
            StatementKind::Declaration if needs[index] => {
                splitter.unexport(statement, names);
                Placement::Move
            }
            StatementKind::Export => splitter.export(statement),
            StatementKind::ReExport => {
                splitter.re_export(statement);
                Placement::Stay
            }
            StatementKind::Inert
                if signature_of(statement).is_some_and(|name| needing.contains(name)) =>
            {
                Placement::Remove
            }
            StatementKind::Declaration | StatementKind::Other | StatementKind::Inert => {
                Placement::Stay
            }
        };
        placements.push(placement);
    }
    splitter.rewrite_reads(&placements);
    splitter.return_exports(source);
    let bound = map
        .imports
        .iter()
        .flat_map(|import| &import.bindings)
        .filter_map(|binding| match binding {
            ImportBinding::Named { local, .. } | ImportBinding::Default { local } => links
                .declarations
                .get(local)
                .map(|handle| (local.clone(), *handle)),
            ImportBinding::Namespace { .. } => None,
        })
        .collect();
    let gives_on = |export: &Export| match export {
        Export::All { specifier } => unit.needing_of(specifier).is_some(),
        _ => false,
    };
    let factory = placements.contains(&Placement::Move)
        || !splitter.returned.is_empty()
        || map.exports.iter().any(gives_on);
    Ok(Split {
        placements,
        edits: splitter.edits,
        returned: splitter.returned,
        bound,
        factory,
    })
}

impl Unit<'_, '_> {
    /// The names of `needing` a specifier gives, if any.
    pub(super) fn needing_of(&self, specifier: &str) -> Option<&BTreeSet<String>> {
        self.links
            .needing
            .get(specifier)
            .filter(|names| !names.is_empty())
    }
}

struct Splitter<'u, 's, 'a> {
    unit: &'u Unit<'s, 'a>,
    binding: &'u str,
    /// The local names of the imports whose modules give them a Localizer.
    imported: &'u BTreeSet<String>,
    /// The names that need a Localizer.
    needing: &'u BTreeSet<String>,
    /// The namespace each specifier of a unit with names that need a
    /// Localizer is read through, and whether the lowering has yet to bind
    /// it with an import of its own.
    namespaces: BTreeMap<String, (String, bool)>,
    edits: Vec<Edit>,
    returned: Vec<String>,
    /// The name an anonymous default export that moves is given.
    default_name: Option<String>,
}

impl Splitter<'_, '_, '_> {
    /// Give each specifier of a unit with names that need a Localizer the
    /// namespace it is read through: one its imports already bind, or a
    /// new one.
    fn name_namespaces(&mut self, names: &mut Names) {
        for import in &self.unit.map.imports {
            if self.unit.needing_of(&import.specifier).is_none() {
                continue;
            }
            for binding in &import.bindings {
                if let ImportBinding::Namespace { local } = binding {
                    self.namespaces
                        .entry(import.specifier.clone())
                        .or_insert_with(|| (local.clone(), false));
                }
            }
        }
        let specifiers: Vec<String> = self
            .unit
            .map
            .imports
            .iter()
            .map(|import| import.specifier.clone())
            .chain(
                self.unit
                    .map
                    .exports
                    .iter()
                    .filter_map(|export| match export {
                        Export::Named { specifier, .. } | Export::All { specifier } => {
                            Some(specifier.clone())
                        }
                        Export::Local { .. } | Export::Namespace { .. } => None,
                    }),
            )
            .collect();
        for specifier in specifiers {
            if self.unit.needing_of(&specifier).is_some()
                && !self.namespaces.contains_key(&specifier)
            {
                let name = names.fresh("unit");
                self.namespaces.insert(specifier, (name, true));
            }
        }
    }

    /// A read of `name` from the instance of the unit `specifier` names.
    fn instance_read(&self, specifier: &str, name: &str) -> String {
        let (namespace, _) = &self.namespaces[specifier];
        format!(
            "{}.instanceOf({namespace}){}",
            self.binding,
            member_access(name)
        )
    }

    /// Rewrite an import of names that need a Localizer: they are read
    /// through a namespace of their module, which the import binds.
    fn import(&mut self, import: &ImportDeclaration<'_>) {
        let specifier = import.source.value.as_str();
        let Some(needing) = self.unit.needing_of(specifier).cloned() else {
            return;
        };
        let declarations = &self.unit.links.declarations;
        // A name that needs a Localizer is read through the namespace of its
        // unit, unless it is a declaration, which the factory binds to its
        // handle; both leave the import.
        let bound = |binding: &ImportDeclarationSpecifier<'_>| match binding {
            ImportDeclarationSpecifier::ImportSpecifier(named) => {
                named.import_kind.is_value() && declarations.contains_key(named.local.name.as_str())
            }
            ImportDeclarationSpecifier::ImportDefaultSpecifier(default) => {
                declarations.contains_key(default.local.name.as_str())
            }
            ImportDeclarationSpecifier::ImportNamespaceSpecifier(_) => false,
        };
        let read = |binding: &ImportDeclarationSpecifier<'_>| {
            !bound(binding)
                && match binding {
                    ImportDeclarationSpecifier::ImportSpecifier(named) => {
                        named.import_kind.is_value()
                            && needing.contains(named.imported.name().as_str())
                    }
                    ImportDeclarationSpecifier::ImportDefaultSpecifier(_) => {
                        needing.contains("default")
                    }
                    ImportDeclarationSpecifier::ImportNamespaceSpecifier(_) => false,
                }
        };
        let specifiers: Vec<&ImportDeclarationSpecifier<'_>> =
            import.specifiers.iter().flatten().collect();
        if !specifiers
            .iter()
            .any(|binding| bound(binding) || read(binding))
        {
            return;
        }
        let source = self.unit.source;
        let quoted = &source[span_range(import.source.span)];
        let mut text = String::new();
        let through = specifiers.iter().any(|binding| read(binding));
        // A new namespace is bound once, where it is first read through.
        if through && !self.namespace_bound(specifier) {
            let (namespace, _) = self.namespaces[specifier].clone();
            let _ = writeln!(text, "import * as {namespace} from {quoted}");
            self.namespaces
                .insert(specifier.to_owned(), (namespace, false));
        }
        let mut default = None;
        let mut named = Vec::new();
        for binding in specifiers {
            if bound(binding) || read(binding) {
                continue;
            }
            match binding {
                ImportDeclarationSpecifier::ImportDefaultSpecifier(specifier) => {
                    default = Some(&source[span_range(specifier.span)]);
                }
                ImportDeclarationSpecifier::ImportSpecifier(specifier) => {
                    named.push(&source[span_range(specifier.span)]);
                }
                ImportDeclarationSpecifier::ImportNamespaceSpecifier(specifier) => {
                    default = Some(&source[span_range(specifier.span)]);
                }
            }
        }
        if default.is_some() || !named.is_empty() {
            let mut kept = Vec::new();
            kept.extend(default.map(str::to_owned));
            if !named.is_empty() {
                kept.push(format!("{{ {} }}", named.join(", ")));
            }
            let _ = write!(text, "import {} from {quoted}", kept.join(", "));
        } else if !through {
            // The unit still runs, and runs where it is imported.
            let _ = write!(text, "import {quoted}");
        } else if text.ends_with('\n') {
            text.pop();
        }
        text.push_str(self.end_of(import.span));
        self.edits.push(Edit {
            range: span_range(import.span),
            parts: vec![Part::Text(text)],
        });
    }

    /// The `;` that ends the statement at `span`, where one does: what is
    /// written in its place ends with it too, since another statement may
    /// follow on the line.
    fn end_of(&self, span: Span) -> &'static str {
        if self.unit.source[span_range(span)].ends_with(';') {
            ";"
        } else {
            ""
        }
    }

    /// Whether an import of the unit, or one an edit adds, binds the
    /// namespace of `specifier`.
    fn namespace_bound(&self, specifier: &str) -> bool {
        self.namespaces
            .get(specifier)
            .is_some_and(|(_, added)| !*added)
    }

    /// Remove `export` from a declaration that moves, naming an anonymous
    /// default export.
    fn unexport(&mut self, statement: &Statement<'_>, names: &mut Names) {
        match statement {
            Statement::ExportNamedDeclaration(export) => {
                if let Some(declaration) = &export.declaration {
                    self.edits.push(Edit::removal(
                        export.span.start as usize..declaration.span().start as usize,
                    ));
                }
            }
            Statement::ExportDefaultDeclaration(export) => {
                let start = export.span.start as usize;
                match &export.declaration {
                    ExportDefaultDeclarationKind::FunctionDeclaration(function) => {
                        self.edits
                            .push(Edit::removal(start..function.span.start as usize));
                        if function.id.is_none() {
                            let name = names.fresh("defaultExport");
                            let at = function
                                .type_parameters
                                .as_ref()
                                .map_or(function.params.span.start, |parameters| {
                                    parameters.span.start
                                }) as usize;
                            // Nothing may be between the two, as in `function() {`.
                            let is_right_after = self.unit.source[..at].ends_with("function");
                            let space = if is_right_after { " " } else { "" };
                            self.edits.push(Edit {
                                range: at..at,
                                parts: vec![Part::Text(format!("{space}{name}"))],
                            });
                            self.default_name = Some(name);
                        }
                    }
                    ExportDefaultDeclarationKind::ClassDeclaration(class) => {
                        self.edits
                            .push(Edit::removal(start..class.span.start as usize));
                        if class.id.is_none() {
                            let name = names.fresh("defaultExport");
                            let at = after_class(self.unit, class);
                            self.edits.push(Edit {
                                range: at..at,
                                parts: vec![Part::Text(format!(" {name}"))],
                            });
                            self.default_name = Some(name);
                        }
                    }
                    expression => {
                        if let Some(expression) = expression.as_expression() {
                            let name = names.fresh("defaultExport");
                            self.edits.push(Edit {
                                range: start..expression.span().start as usize,
                                parts: vec![Part::Text(format!("const {name} = "))],
                            });
                            self.default_name = Some(name);
                        }
                    }
                }
            }
            _ => {}
        }
    }

    /// Take out of an export list the names that need a Localizer, which
    /// the factory returns instead.
    fn export(&mut self, statement: &Statement<'_>) -> Placement {
        let source = self.unit.source;
        match statement {
            Statement::ExportNamedDeclaration(export) => {
                let mut kept = Vec::new();
                for specifier in &export.specifiers {
                    let local = specifier.local.name();
                    if specifier.export_kind.is_value() && self.needing.contains(local.as_str()) {
                        continue;
                    }
                    kept.push(&source[span_range(specifier.span)]);
                }
                if kept.len() == export.specifiers.len() {
                    Placement::Stay
                } else if kept.is_empty() {
                    Placement::Remove
                } else {
                    let end = self.end_of(export.span);
                    let text = format!("export {{ {} }}{end}", kept.join(", "));
                    self.edits.push(Edit {
                        range: span_range(export.span),
                        parts: vec![Part::Text(text)],
                    });
                    Placement::Stay
                }
            }
            Statement::ExportDefaultDeclaration(export) => {
                match export.declaration.as_expression().map(unwrapped) {
                    Some(Expression::Identifier(identifier))
                        if self.needing.contains(identifier.name.as_str()) =>
                    {
                        Placement::Remove
                    }
                    _ => Placement::Stay,
                }
            }
            _ => Placement::Stay,
        }
    }

    /// Take out of a re-export the names that need a Localizer, which the
    /// factory returns as getters, and bind the namespace they are read
    /// through.
    fn re_export(&mut self, statement: &Statement<'_>) {
        let source = self.unit.source;
        let (specifier, span) = match statement {
            Statement::ExportNamedDeclaration(export) => match &export.source {
                Some(from) => (from.value.as_str(), export.span),
                None => return,
            },
            Statement::ExportAllDeclaration(export) if export.exported.is_none() => {
                (export.source.value.as_str(), export.span)
            }
            _ => return,
        };
        let Some(needing) = self.unit.needing_of(specifier).cloned() else {
            return;
        };
        let passes_on = match statement {
            Statement::ExportNamedDeclaration(export) => {
                export.specifiers.iter().any(|specifier| {
                    specifier.export_kind.is_value()
                        && needing.contains(specifier.local.name().as_str())
                })
            }
            _ => needing.iter().any(|name| name != "default"),
        };
        if !passes_on {
            return;
        }
        let mut text = String::new();
        if !self.namespace_bound(specifier) {
            let (namespace, _) = self.namespaces[specifier].clone();
            let quoted = match statement {
                Statement::ExportNamedDeclaration(export) => {
                    &source[span_range(export.source.as_ref().expect("checked").span)]
                }
                Statement::ExportAllDeclaration(export) => &source[span_range(export.source.span)],
                _ => unreachable!(),
            };
            let _ = writeln!(text, "import * as {namespace} from {quoted}");
            self.namespaces
                .insert(specifier.to_owned(), (namespace, false));
        }
        match statement {
            Statement::ExportNamedDeclaration(export) => {
                let quoted = &source[span_range(export.source.as_ref().expect("checked").span)];
                let kept: Vec<&str> = export
                    .specifiers
                    .iter()
                    .filter(|specifier| {
                        !(specifier.export_kind.is_value()
                            && needing.contains(specifier.local.name().as_str()))
                    })
                    .map(|specifier| &source[span_range(specifier.span)])
                    .collect();
                if !kept.is_empty() {
                    let _ = write!(text, "export {{ {} }} from {quoted}", kept.join(", "));
                } else if text.ends_with('\n') {
                    text.pop();
                }
                text.push_str(self.end_of(span));
            }
            _ => text.push_str(&source[span_range(span)]),
        }
        self.edits.push(Edit {
            range: span_range(span),
            parts: vec![Part::Text(text)],
        });
    }

    /// Read each imported name that needs a Localizer, where a moved
    /// declaration reads it, from the instance of its module.
    fn rewrite_reads(&mut self, placements: &[Placement]) {
        let scoping = self.unit.semantic.scoping();
        let nodes = self.unit.semantic.nodes();
        let map = self.unit.map;
        let mut edits = Vec::new();
        for import in &map.imports {
            for binding in &import.bindings {
                let (local, name) = match binding {
                    ImportBinding::Named { imported, local } => (local, imported.as_str()),
                    ImportBinding::Default { local } => (local, "default"),
                    ImportBinding::Namespace { .. } => continue,
                };
                if !self.imported.contains(local) {
                    continue;
                }
                let Some(symbol) =
                    scoping.get_binding(scoping.root_scope_id(), local.as_str().into())
                else {
                    continue;
                };
                let read = self.instance_read(&import.specifier, name);
                for reference in scoping.get_resolved_references(symbol) {
                    if !reference.is_value() {
                        continue;
                    }
                    let span = nodes.kind(reference.node_id()).span();
                    let moved = map
                        .containing(span.start as usize)
                        .is_some_and(|index| placements[index] == Placement::Move);
                    if !moved {
                        continue;
                    }
                    let shorthand = matches!(
                        nodes.parent_kind(reference.node_id()),
                        AstKind::ObjectProperty(property) if property.shorthand
                    );
                    edits.push(Edit {
                        range: span_range(span),
                        parts: vec![Part::Text(if shorthand {
                            format!("{local}: (0, {read})")
                        } else {
                            format!("(0, {read})")
                        })],
                    });
                }
            }
        }
        self.edits.extend(edits);
    }

    /// Return from the factory each export that needs a Localizer: a moved
    /// binding by name, and one passed on from another unit as a getter.
    fn return_exports(&mut self, _source: &str) {
        let map = self.unit.map;
        let mut returned = Vec::new();
        let mut local_exports = BTreeSet::new();
        for export in &map.exports {
            match export {
                Export::Local { exported, local } => {
                    local_exports.insert(exported.clone());
                    if !self.needing.contains(local) {
                        continue;
                    }
                    if let Some((specifier, name)) = self.import_of(local) {
                        returned.push(getter(exported, &self.instance_read(&specifier, &name)));
                    } else {
                        let local = if local == DEFAULT {
                            self.default_name.clone().unwrap_or_else(|| local.clone())
                        } else {
                            local.clone()
                        };
                        returned.push(property(exported, &local));
                    }
                }
                Export::Named {
                    exported,
                    specifier,
                    imported,
                } => {
                    local_exports.insert(exported.clone());
                    if self
                        .unit
                        .needing_of(specifier)
                        .is_some_and(|needing| needing.contains(imported))
                    {
                        returned.push(getter(exported, &self.instance_read(specifier, imported)));
                    }
                }
                Export::Namespace { exported, .. } => {
                    local_exports.insert(exported.clone());
                }
                Export::All { .. } => {}
            }
        }
        // A name `export *` passes on, unless the unit exports it itself.
        let mut starred = BTreeSet::new();
        for export in &map.exports {
            if let Export::All { specifier } = export {
                for name in self.unit.needing_of(specifier).into_iter().flatten() {
                    if name != "default"
                        && !local_exports.contains(name)
                        && starred.insert(name.clone())
                    {
                        returned.push(getter(name, &self.instance_read(specifier, name)));
                    }
                }
            }
        }
        self.returned = returned;
    }

    /// The specifier and the exported name of the import that binds `local`.
    fn import_of(&self, local: &str) -> Option<(String, String)> {
        if !self.imported.contains(local) {
            return None;
        }
        self.unit.map.imports.iter().find_map(|import| {
            import.bindings.iter().find_map(|binding| match binding {
                ImportBinding::Named {
                    imported,
                    local: bound,
                } if bound == local => Some((import.specifier.clone(), imported.clone())),
                ImportBinding::Default { local: bound } if bound == local => {
                    Some((import.specifier.clone(), "default".to_owned()))
                }
                _ => None,
            })
        })
    }
}

/// The function, by its name, or by [`DEFAULT`] without one, that `statement`
/// is a signature of, before the one that has its body.
fn signature_of<'s>(statement: &'s Statement<'_>) -> Option<&'s str> {
    let function = match statement {
        Statement::FunctionDeclaration(function) => function,
        Statement::ExportNamedDeclaration(export) => match &export.declaration {
            Some(Declaration::FunctionDeclaration(function)) => function,
            _ => return None,
        },
        Statement::ExportDefaultDeclaration(export) => match &export.declaration {
            ExportDefaultDeclarationKind::FunctionDeclaration(function) => function,
            _ => return None,
        },
        _ => return None,
    };
    let name = || function.id.as_ref().map_or(DEFAULT, |id| id.name.as_str());
    function.body.is_none().then(name)
}

/// The offset after the keyword `class` of `class`, which `abstract` may come
/// before.
fn after_class(unit: &Unit<'_, '_>, class: &Class<'_>) -> usize {
    const KEYWORD: &str = "class";
    let start = class.span.start as usize;
    let comments = &unit.program.comments;
    let is_in_a_comment = |at: usize| {
        let mut ranges = comments.iter().map(|comment| span_range(comment.span));
        ranges.any(|comment| comment.contains(&at))
    };
    let found = unit.source[start..].match_indices(KEYWORD);
    let mut keywords = found.map(|(at, _)| start + at);
    let keyword = keywords.find(|at| !is_in_a_comment(*at));
    keyword.unwrap_or(start) + KEYWORD.len()
}

/// A property of the returned object holding `local` as `exported`.
fn property(exported: &str, local: &str) -> String {
    if exported == local && is_identifier(exported) {
        exported.to_owned()
    } else {
        format!("{}: {local}", key(exported))
    }
}

/// A getter of the returned object reading `read` as `exported`.
fn getter(exported: &str, read: &str) -> String {
    format!("get {}() {{ return {read} }}", key(exported))
}

/// `name` as a property key.
pub(super) fn key(name: &str) -> String {
    if is_identifier(name) {
        name.to_owned()
    } else {
        serde_json::to_string(name).expect("a string serializes")
    }
}

/// `name` as a member access.
pub(super) fn member_access(name: &str) -> String {
    if is_identifier(name) {
        format!(".{name}")
    } else {
        format!(
            "[{}]",
            serde_json::to_string(name).expect("a string serializes")
        )
    }
}

/// Whether `name` is an identifier as written in a member access.
pub(super) fn is_identifier(name: &str) -> bool {
    let mut characters = name.chars();
    characters
        .next()
        .is_some_and(|first| first == '_' || first == '$' || first.is_ascii_alphabetic())
        && characters.all(|character| {
            character == '_' || character == '$' || character.is_ascii_alphanumeric()
        })
}

pub(super) fn span_range(span: Span) -> Range<usize> {
    span.start as usize..span.end as usize
}
