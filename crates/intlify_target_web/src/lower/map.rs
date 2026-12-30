// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! What one unit's top level holds, so that the build can tell which of its
//! declarations need a Localizer.
//!
//! Each top-level statement is read once: what it declares, which top-level
//! bindings it reads as values, and whether it holds a site that formats or
//! declares a message. An exclusion formats nothing, so its site is not
//! counted, and a name read only in a type is not read. Imports and exports
//! are listed with their specifiers and names, so that the build can follow
//! them across units.
//!
//! A statement needs a Localizer when it holds such a site or reads a name
//! that needs one: a name that a statement needing one declares, or an
//! imported name whose module gives it one. So does another statement that
//! declares such a name, as a namespace does that of a function. Within the
//! unit this is repeated until nothing changes. An export list and a
//! re-export read nothing in this sense: they only pass names on.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

use oxc_allocator::Allocator;
use oxc_ast::ast::{
    BindingPattern, Declaration, ExportDefaultDeclarationKind, Expression,
    ImportDeclarationSpecifier, Program, Statement, VariableDeclarationKind,
};
use oxc_semantic::{Semantic, SemanticBuilder};
use oxc_span::{GetSpan, SourceType};

use super::taken::{taken_from, Taken};
use super::{parse, unwrapped, LoweringFailure, Site};

/// The name a default export that declares no name of its own is known by
/// within the unit. It is no identifier, so no binding of the source spells
/// it.
pub const DEFAULT: &str = "*default*";

/// One import declaration that binds values or runs its module.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Import {
    /// The module specifier, as written.
    pub specifier: String,
    /// The values it binds, in the order written.
    pub bindings: Vec<ImportBinding>,
}

/// One value an import binds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImportBinding {
    /// `import { imported as local } from`.
    Named {
        /// The name the module exports it by.
        imported: String,
        /// The name the unit binds.
        local: String,
    },
    /// `import local from`.
    Default {
        /// The name the unit binds.
        local: String,
    },
    /// `import * as local from`.
    Namespace {
        /// The name the unit binds.
        local: String,
    },
}

impl ImportBinding {
    /// The name the unit binds.
    #[must_use]
    pub fn local(&self) -> &str {
        match self {
            Self::Named { local, .. } | Self::Default { local } | Self::Namespace { local } => {
                local
            }
        }
    }
}

/// One value the unit exports, or the values it exports from another module.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Export {
    /// A top-level binding of the unit, or [`DEFAULT`].
    Local {
        /// The name it is exported by.
        exported: String,
        /// The binding.
        local: String,
    },
    /// `export { imported as exported } from`.
    Named {
        /// The name it is exported by.
        exported: String,
        /// The module specifier, as written.
        specifier: String,
        /// The name the other module exports it by.
        imported: String,
    },
    /// `export * from`: every name the other module exports but its default.
    All {
        /// The module specifier, as written.
        specifier: String,
    },
    /// `export * as exported from`: the other module's namespace.
    Namespace {
        /// The name it is exported by.
        exported: String,
        /// The module specifier, as written.
        specifier: String,
    },
}

/// What a top-level statement is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatementKind {
    /// An import that binds values or runs its module.
    Import,
    /// A declaration, exported or not, or a default export of anything but
    /// a name.
    Declaration,
    /// An export list without a source, or a default export of a name: it
    /// passes names on.
    Export,
    /// An export from another module.
    ReExport,
    /// A type, an ambient declaration, a signature of a function whose body a
    /// later statement has, or an empty statement, which never runs.
    Inert,
    /// Anything else, which runs when the module is evaluated.
    Other,
}

/// One top-level statement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TopStatement {
    /// Its range in the source.
    pub range: Range<usize>,
    /// What it is.
    pub kind: StatementKind,
    /// The top-level names it declares, with [`DEFAULT`] for a default
    /// export that declares no name.
    pub declares: BTreeSet<String>,
    /// The top-level names, imports included, it reads as values, each with
    /// the offset of its first read. What it takes out of the namespace of a
    /// module is read too: as `page.render`, and as `page.*` where the code
    /// makes the name, or takes every one.
    pub reads: BTreeMap<String, usize>,
    /// Whether it holds a site that formats or declares a message.
    pub site: bool,
}

/// What a unit's top level holds.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UnitMap {
    /// Its imports of values, in order.
    pub imports: Vec<Import>,
    /// Its exports of values, in order.
    pub exports: Vec<Export>,
    /// Its top-level statements, in order.
    pub statements: Vec<TopStatement>,
    /// The handle of each `mf2` declaration a top-level `const` binding
    /// holds, by the binding's name.
    pub declarations: BTreeMap<String, usize>,
}

impl UnitMap {
    /// Read the top level of `source`, whose recognized sites are `sites`.
    ///
    /// # Errors
    ///
    /// When `source` does not parse.
    pub fn of(
        source: &str,
        source_type: SourceType,
        sites: &[Site],
    ) -> Result<Self, LoweringFailure> {
        let allocator = Allocator::default();
        let program = parse(&allocator, source, source_type)?;
        let semantic = semantic(&program);
        Ok(Self::read(&program, &semantic, sites))
    }

    /// Read the top level of `program`, whose recognized sites are `sites`.
    pub(super) fn read(program: &Program<'_>, semantic: &Semantic<'_>, sites: &[Site]) -> Self {
        let mut map = Self {
            declarations: declarations(program, sites),
            ..Self::default()
        };
        // Whether each statement exports every name it declares.
        let mut exported = Vec::with_capacity(program.body.len());
        for statement in &program.body {
            let mut declares = BTreeSet::new();
            let (kind, exports_all) = map.classify(statement, &mut declares);
            exported.push(exports_all);
            map.statements.push(TopStatement {
                range: range_of(statement),
                kind,
                declares,
                reads: BTreeMap::new(),
                site: false,
            });
        }
        let bindings = map.imports.iter().flat_map(|import| &import.bindings);
        let namespaces: BTreeSet<String> = bindings
            .filter(|binding| matches!(binding, ImportBinding::Namespace { .. }))
            .map(|binding| binding.local().to_owned())
            .collect();
        let scoping = semantic.scoping();
        let nodes = semantic.nodes();
        for symbol in scoping.iter_bindings_in(scoping.root_scope_id()) {
            let name = scoping.symbol_name(symbol);
            // A type, and a namespace, may have the name of what has a value.
            // One that holds types alone has none itself.
            let all = scoping.symbol_redeclarations(symbol);
            let only = all.is_empty().then(|| scoping.symbol_span(symbol));
            let declared = all
                .iter()
                .filter(|one| !one.flags.is_namespace_module())
                .map(|one| one.span)
                .chain(only);
            for span in declared {
                if let Some(index) = map.containing(span.start as usize) {
                    let statement = &mut map.statements[index];
                    if statement.kind == StatementKind::Declaration {
                        statement.declares.insert(name.to_owned());
                    }
                }
            }
            for reference in scoping.get_resolved_references(symbol) {
                if !reference.is_value() {
                    continue;
                }
                let at = nodes.kind(reference.node_id()).span().start as usize;
                let Some(index) = map.containing(at) else {
                    continue;
                };
                let mut read = vec![name.to_owned()];
                if namespaces.contains(name) {
                    let taken = taken_from(nodes, reference.node_id());
                    read.extend(taken.iter().map(|(taken, _)| taken.read_from(name)));
                }
                let reads = &mut map.statements[index].reads;
                for name in read {
                    // The references come in the order of the source.
                    reads.entry(name).or_insert(at);
                }
            }
        }
        // An exported declaration exports every name it declares, in the
        // order the names sort, after the exports written as lists.
        for (statement, exports_all) in map.statements.iter().zip(exported) {
            if exports_all {
                for name in &statement.declares {
                    map.exports.push(Export::Local {
                        exported: name.clone(),
                        local: name.clone(),
                    });
                }
            }
        }
        for site in sites {
            if let Some(index) = site.message_at().and_then(|at| map.containing(at)) {
                map.statements[index].site = true;
            }
        }
        map
    }

    /// Which statements need a Localizer, given the names of the unit's
    /// imports whose modules give them one.
    #[must_use]
    pub fn needing(&self, imported: &BTreeSet<String>) -> Vec<bool> {
        self.decide(imported).0
    }

    /// The names that need a Localizer: those `imported` names, and those
    /// the statements that need one declare.
    #[must_use]
    pub fn needing_names(&self, imported: &BTreeSet<String>) -> BTreeSet<String> {
        self.decide(imported).1
    }

    /// The names the unit exports from its own bindings, or from its
    /// imports, that need a Localizer.
    #[must_use]
    pub fn exported_needing(&self, imported: &BTreeSet<String>) -> BTreeSet<String> {
        let names = self.needing_names(imported);
        self.exports
            .iter()
            .filter_map(|export| match export {
                Export::Local { exported, local } if names.contains(local) => {
                    Some(exported.clone())
                }
                _ => None,
            })
            .collect()
    }

    fn decide(&self, imported: &BTreeSet<String>) -> (Vec<bool>, BTreeSet<String>) {
        let mut names = imported.clone();
        let mut needs = vec![false; self.statements.len()];
        loop {
            let mut changed = false;
            for (index, statement) in self.statements.iter().enumerate() {
                if needs[index]
                    || !matches!(
                        statement.kind,
                        StatementKind::Declaration | StatementKind::Other
                    )
                {
                    continue;
                }
                let mut names_in_it = statement.reads.keys().chain(&statement.declares);
                if statement.site || names_in_it.any(|name| names.contains(name)) {
                    needs[index] = true;
                    changed = true;
                    names.extend(statement.declares.iter().cloned());
                }
            }
            if !changed {
                return (needs, names);
            }
        }
    }

    /// The index of the statement whose range holds `at`.
    pub(super) fn containing(&self, at: usize) -> Option<usize> {
        let index = self
            .statements
            .partition_point(|statement| statement.range.start <= at)
            .checked_sub(1)?;
        (at < self.statements[index].range.end).then_some(index)
    }

    /// What `statement` is, with the imports and exports it adds and the
    /// names it declares that semantic analysis does not bind, and whether
    /// it exports every name it declares.
    fn classify(
        &mut self,
        statement: &Statement<'_>,
        declares: &mut BTreeSet<String>,
    ) -> (StatementKind, bool) {
        match statement {
            Statement::ImportDeclaration(import) => {
                if import.import_kind.is_type() {
                    return (StatementKind::Inert, false);
                }
                let bindings = import
                    .specifiers
                    .iter()
                    .flatten()
                    .filter_map(|specifier| match specifier {
                        ImportDeclarationSpecifier::ImportSpecifier(named) => {
                            named.import_kind.is_value().then(|| ImportBinding::Named {
                                imported: named.imported.name().to_string(),
                                local: named.local.name.to_string(),
                            })
                        }
                        ImportDeclarationSpecifier::ImportDefaultSpecifier(default) => {
                            Some(ImportBinding::Default {
                                local: default.local.name.to_string(),
                            })
                        }
                        ImportDeclarationSpecifier::ImportNamespaceSpecifier(namespace) => {
                            Some(ImportBinding::Namespace {
                                local: namespace.local.name.to_string(),
                            })
                        }
                    })
                    .collect();
                self.imports.push(Import {
                    specifier: import.source.value.to_string(),
                    bindings,
                });
                (StatementKind::Import, false)
            }
            Statement::ExportNamedDeclaration(export) => {
                if export.export_kind.is_type() {
                    return (StatementKind::Inert, false);
                }
                if let Some(declaration) = &export.declaration {
                    return (declaration_kind(declaration), true);
                }
                let specifiers = export
                    .specifiers
                    .iter()
                    .filter(|specifier| specifier.export_kind.is_value());
                if let Some(source) = &export.source {
                    for specifier in specifiers {
                        self.exports.push(Export::Named {
                            exported: specifier.exported.name().to_string(),
                            specifier: source.value.to_string(),
                            imported: specifier.local.name().to_string(),
                        });
                    }
                    (StatementKind::ReExport, false)
                } else {
                    for specifier in specifiers {
                        self.exports.push(Export::Local {
                            exported: specifier.exported.name().to_string(),
                            local: specifier.local.name().to_string(),
                        });
                    }
                    (StatementKind::Export, false)
                }
            }
            Statement::ExportAllDeclaration(export) => {
                if export.export_kind.is_type() {
                    return (StatementKind::Inert, false);
                }
                let specifier = export.source.value.to_string();
                self.exports.push(match &export.exported {
                    Some(exported) => Export::Namespace {
                        exported: exported.name().to_string(),
                        specifier,
                    },
                    None => Export::All { specifier },
                });
                (StatementKind::ReExport, false)
            }
            Statement::ExportDefaultDeclaration(export) => {
                let named = match &export.declaration {
                    ExportDefaultDeclarationKind::FunctionDeclaration(function) => {
                        if function.body.is_none() {
                            return (StatementKind::Inert, false);
                        }
                        function.id.as_ref().map(|id| id.name.to_string())
                    }
                    ExportDefaultDeclarationKind::ClassDeclaration(class) => {
                        class.id.as_ref().map(|id| id.name.to_string())
                    }
                    ExportDefaultDeclarationKind::TSInterfaceDeclaration(_) => {
                        return (StatementKind::Inert, false);
                    }
                    expression => match expression.as_expression().map(unwrapped) {
                        Some(Expression::Identifier(identifier)) => {
                            self.exports.push(Export::Local {
                                exported: "default".to_owned(),
                                local: identifier.name.to_string(),
                            });
                            return (StatementKind::Export, false);
                        }
                        _ => None,
                    },
                };
                let local = named.unwrap_or_else(|| {
                    declares.insert(DEFAULT.to_owned());
                    DEFAULT.to_owned()
                });
                self.exports.push(Export::Local {
                    exported: "default".to_owned(),
                    local,
                });
                (StatementKind::Declaration, false)
            }
            Statement::EmptyStatement(_)
            | Statement::TSTypeAliasDeclaration(_)
            | Statement::TSInterfaceDeclaration(_) => (StatementKind::Inert, false),
            statement => match statement.as_declaration() {
                Some(declaration) => (declaration_kind(declaration), false),
                None => (StatementKind::Other, false),
            },
        }
    }
}

/// The semantic analysis of `program`, with the node store that finds the
/// place of each reference.
pub(super) fn semantic<'a>(program: &'a Program<'a>) -> Semantic<'a> {
    SemanticBuilder::new()
        .with_build_nodes(true)
        .build(program)
        .semantic
}

/// The handle of each `mf2` declaration a top-level `const` binding of
/// `program` holds, directly or exported, by the binding's name: the binding
/// is initialized with the tag, seen through parentheses and TypeScript's
/// assertions, that the declaration site at the tag's range names.
fn declarations(program: &Program<'_>, sites: &[Site]) -> BTreeMap<String, usize> {
    let handles: BTreeMap<(usize, usize), usize> = sites
        .iter()
        .filter_map(|site| match site {
            Site::Mf2Declaration { range, handle } => Some(((range.start, range.end), *handle)),
            _ => None,
        })
        .collect();
    let mut found = BTreeMap::new();
    for statement in &program.body {
        let declaration = match statement {
            Statement::VariableDeclaration(declaration) => declaration,
            Statement::ExportNamedDeclaration(export) => match &export.declaration {
                Some(Declaration::VariableDeclaration(declaration)) => declaration,
                _ => continue,
            },
            _ => continue,
        };
        if declaration.kind != VariableDeclarationKind::Const {
            continue;
        }
        for declarator in &declaration.declarations {
            let (BindingPattern::BindingIdentifier(binding), Some(init)) =
                (&declarator.id, &declarator.init)
            else {
                continue;
            };
            let Expression::TaggedTemplateExpression(tag) = unwrapped(init) else {
                continue;
            };
            if let Some(handle) = handles.get(&(tag.span.start as usize, tag.span.end as usize)) {
                found.insert(binding.name.to_string(), *handle);
            }
        }
    }
    found
}

/// What lowering a unit needs to know of the units it imports from.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Links {
    /// For each specifier of the unit's imports and re-exports that names a
    /// unit, the names that unit exports that need a Localizer.
    pub needing: BTreeMap<String, BTreeSet<String>>,
    /// The handle of each `mf2` declaration of another unit that an import
    /// of the unit names, by the import's local name.
    pub declarations: BTreeMap<String, usize>,
}

impl Links {
    /// The local names of `map`'s imports whose modules give them a
    /// Localizer. A namespace is never one, since it passes the module on, but
    /// each such name taken out of it is, as [`TopStatement::reads`] names it.
    #[must_use]
    pub fn imported_locals(&self, map: &UnitMap) -> BTreeSet<String> {
        let mut locals = BTreeSet::new();
        for import in &map.imports {
            let Some(needing) = self.needing.get(&import.specifier) else {
                continue;
            };
            for binding in &import.bindings {
                let name = match binding {
                    ImportBinding::Named { imported, .. } => imported.as_str(),
                    ImportBinding::Default { .. } => "default",
                    ImportBinding::Namespace { local } => {
                        locals.extend(needing.iter().flat_map(|name| {
                            let taken = [Taken::Name(name.into()), Taken::Others];
                            taken.map(|taken| taken.read_from(local))
                        }));
                        continue;
                    }
                };
                if needing.contains(name) {
                    locals.insert(binding.local().to_owned());
                }
            }
        }
        locals
    }

    /// The names `map` exports that need a Localizer: of its own bindings
    /// and imports, and those it exports from another unit, every name but
    /// the default for `export *`.
    #[must_use]
    pub fn exported(&self, map: &UnitMap) -> BTreeSet<String> {
        let mut names = map.exported_needing(&self.imported_locals(map));
        // A name the unit exports itself, needing a Localizer or not, is
        // the one an import of it reads, not one `export *` passes on.
        let own: BTreeSet<&str> = map
            .exports
            .iter()
            .filter_map(|export| match export {
                Export::Local { exported, .. }
                | Export::Named { exported, .. }
                | Export::Namespace { exported, .. } => Some(exported.as_str()),
                Export::All { .. } => None,
            })
            .collect();
        for export in &map.exports {
            match export {
                Export::Named {
                    exported,
                    specifier,
                    imported,
                } if self
                    .needing
                    .get(specifier)
                    .is_some_and(|needing| needing.contains(imported)) =>
                {
                    names.insert(exported.clone());
                }
                Export::All { specifier } => names.extend(
                    self.needing
                        .get(specifier)
                        .into_iter()
                        .flatten()
                        .filter(|name| *name != "default" && !own.contains(name.as_str()))
                        .cloned(),
                ),
                _ => {}
            }
        }
        names
    }

    /// Whether `map` imports or exports anything from a unit with names that
    /// need a Localizer, which lowering then has to rewrite or check.
    #[must_use]
    pub fn touches(&self, map: &UnitMap) -> bool {
        let needing = |specifier: &String| {
            self.needing
                .get(specifier)
                .is_some_and(|names| !names.is_empty())
        };
        map.imports.iter().any(|import| needing(&import.specifier))
            || map.exports.iter().any(|export| match export {
                Export::Named { specifier, .. }
                | Export::All { specifier }
                | Export::Namespace { specifier, .. } => needing(specifier),
                Export::Local { .. } => false,
            })
    }
}

/// The range of `statement`, with the decorators of a class that stand before
/// its `export`, which its own span leaves out.
fn range_of(statement: &Statement<'_>) -> Range<usize> {
    let class = match statement {
        Statement::ExportNamedDeclaration(export) => match &export.declaration {
            Some(Declaration::ClassDeclaration(class)) => Some(class),
            _ => None,
        },
        Statement::ExportDefaultDeclaration(export) => match &export.declaration {
            ExportDefaultDeclarationKind::ClassDeclaration(class) => Some(class),
            _ => None,
        },
        _ => None,
    };
    let span = statement.span();
    let first = class.and_then(|class| class.decorators.first());
    let start = first.map_or(span.start, |first| first.span.start.min(span.start));
    start as usize..span.end as usize
}

/// What a declaration is: inert when it is only a type, or a signature, or
/// ambient.
fn declaration_kind(declaration: &Declaration<'_>) -> StatementKind {
    let is_type = match declaration {
        Declaration::TSTypeAliasDeclaration(_) | Declaration::TSInterfaceDeclaration(_) => true,
        Declaration::FunctionDeclaration(function) => function.body.is_none(),
        _ => false,
    };
    if is_type || declaration.declare() {
        StatementKind::Inert
    } else {
        StatementKind::Declaration
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map(source: &str, sites: &[Site]) -> UnitMap {
        UnitMap::of(source, SourceType::ts(), sites).expect("the source parses")
    }

    fn names(names: &[&str]) -> BTreeSet<String> {
        names.iter().map(|name| (*name).to_owned()).collect()
    }

    /// The names `statement` reads.
    fn read(statement: &TopStatement) -> BTreeSet<String> {
        statement.reads.keys().cloned().collect()
    }

    fn range(source: &str, needle: &str) -> Range<usize> {
        let start = source.find(needle).expect("the needle is in the source");
        start..start + needle.len()
    }

    #[test]
    fn each_statement_declares_and_reads_top_level_names() {
        let source = "import { clamp } from './clamp'\n\
                      const LIMIT = 99\n\
                      function label(n: number) { const local = n; return clamp(local, LIMIT) }\n\
                      export class App { show() { return label(1) } }\n";
        let map = map(source, &[]);
        let kinds: Vec<StatementKind> = map.statements.iter().map(|s| s.kind).collect();
        assert_eq!(
            kinds,
            [
                StatementKind::Import,
                StatementKind::Declaration,
                StatementKind::Declaration,
                StatementKind::Declaration
            ]
        );
        // An import binds names, but declares none of the unit's own.
        assert!(map.statements[0].declares.is_empty());
        assert_eq!(map.statements[1].declares, names(&["LIMIT"]));
        assert_eq!(map.statements[2].declares, names(&["label"]));
        // A local of the function is no top-level name.
        assert_eq!(read(&map.statements[2]), names(&["LIMIT", "clamp"]));
        assert_eq!(read(&map.statements[3]), names(&["label"]));
        assert_eq!(
            map.exports,
            [Export::Local {
                exported: "App".to_owned(),
                local: "App".to_owned()
            }]
        );
    }

    #[test]
    fn a_name_is_read_where_it_first_is() {
        let source = "const one = 1\nconst two = 2\nshow(two, one, two)\n";
        let map = map(source, &[]);
        let at = |needle: &str| source.rfind(needle).expect("the needle is in the source");
        assert_eq!(
            map.statements[2].reads,
            BTreeMap::from([
                ("one".to_owned(), at("one, two)")),
                ("two".to_owned(), at("two, one, two)")),
            ])
        );
    }

    #[test]
    fn what_is_taken_out_of_a_namespace_is_read_with_it() {
        let source = "import * as page from './page'\n\
                      import other from './other'\n\
                      page.render(other.title)\n\
                      const { title: text } = page\n\
                      show({ ...page })\n\
                      page[text]()\n\
                      show(page)\n";
        let map = map(source, &[]);
        let reads: Vec<BTreeSet<String>> = map.statements[2..].iter().map(read).collect();
        assert_eq!(
            reads,
            [
                names(&["other", "page", "page.render"]),
                names(&["page", "page.title"]),
                names(&["page", "page.*"]),
                names(&["page", "page.*", "text"]),
                names(&["page"]),
            ]
        );
    }

    #[test]
    fn a_name_that_is_no_identifier_is_taken_out_of_a_namespace_as_it_is_written() {
        let source = "import * as page from './page'\n\
                      page['*'](page['save as'])\n\
                      page[name]()\n";
        let map = map(source, &[]);
        assert_eq!(
            read(&map.statements[1]),
            names(&["page", "page[\"*\"]", "page[\"save as\"]"])
        );
        // An export of that name is not every export.
        assert_eq!(read(&map.statements[2]), names(&["page", "page.*"]));
    }

    #[test]
    fn the_decorators_before_an_export_are_part_of_its_statement() {
        let classes = [
            "@mark(size) @one export class First {}",
            "@mark(size)\nexport default abstract class {}",
            "@mark(size) export default class Named {}",
            "export @mark(size) class After {}",
            "@mark(size) class Alone {}",
        ];
        for class in classes {
            let source = format!("const size = 1\n{class}\nconst last = 2\n");
            let map = map(&source, &[]);
            assert_eq!(&source[map.statements[1].range.clone()], class);
            assert_eq!(read(&map.statements[1]), names(&["size"]), "{class}");
        }
    }

    #[test]
    fn a_name_read_only_in_a_type_is_not_read() {
        let source = "const shape = { a: 1 }\n\
                      type Shape = typeof shape\n\
                      function size(value: Shape): number { return 1 }\n";
        let map = map(source, &[]);
        assert!(map.statements[2].reads.is_empty());
        assert_eq!(map.statements[1].kind, StatementKind::Inert);
    }

    #[test]
    fn a_site_counts_where_it_lies_unless_it_is_an_exclusion() {
        let source = "const greeting = mf2`Hello`\n\
                      const brand = noIntent('Intlify', 'Product name')\n\
                      export function render() { return intent('Save') }\n";
        let sites = [
            Site::Mf2Declaration {
                range: range(source, "mf2`Hello`"),
                handle: 0,
            },
            Site::Exclusion {
                call: range(source, "noIntent('Intlify', 'Product name')"),
            },
            Site::InlineIntent {
                call: range(source, "intent('Save')"),
                handle: 1,
                use_index: 0,
                assembles: false,
            },
        ];
        let map = map(source, &sites);
        let marked: Vec<bool> = map.statements.iter().map(|s| s.site).collect();
        assert_eq!(marked, [true, false, true]);
    }

    #[test]
    fn imports_and_exports_are_listed_with_their_names() {
        let source = "import one, { two as second, type Three } from './a'\n\
                      import * as all from './b'\n\
                      import type { Four } from './c'\n\
                      import './d'\n\
                      const local = 1\n\
                      export { local as renamed, second }\n\
                      export { five as six } from './e'\n\
                      export * from './f'\n\
                      export * as seven from './g'\n\
                      export type { Four }\n";
        let map = map(source, &[]);
        assert_eq!(
            map.imports,
            [
                Import {
                    specifier: "./a".to_owned(),
                    bindings: vec![
                        ImportBinding::Default {
                            local: "one".to_owned()
                        },
                        ImportBinding::Named {
                            imported: "two".to_owned(),
                            local: "second".to_owned()
                        },
                    ],
                },
                Import {
                    specifier: "./b".to_owned(),
                    bindings: vec![ImportBinding::Namespace {
                        local: "all".to_owned()
                    }],
                },
                Import {
                    specifier: "./d".to_owned(),
                    bindings: vec![],
                },
            ]
        );
        assert_eq!(
            map.exports,
            [
                Export::Local {
                    exported: "renamed".to_owned(),
                    local: "local".to_owned()
                },
                Export::Local {
                    exported: "second".to_owned(),
                    local: "second".to_owned()
                },
                Export::Named {
                    exported: "six".to_owned(),
                    specifier: "./e".to_owned(),
                    imported: "five".to_owned()
                },
                Export::All {
                    specifier: "./f".to_owned()
                },
                Export::Namespace {
                    exported: "seven".to_owned(),
                    specifier: "./g".to_owned()
                },
            ]
        );
        let kinds: Vec<StatementKind> = map.statements.iter().map(|s| s.kind).collect();
        assert_eq!(
            kinds,
            [
                StatementKind::Import,
                StatementKind::Import,
                StatementKind::Inert,
                StatementKind::Import,
                StatementKind::Declaration,
                StatementKind::Export,
                StatementKind::ReExport,
                StatementKind::ReExport,
                StatementKind::ReExport,
                StatementKind::Inert
            ]
        );
        // An export list passes names on; it is no declaration that reads them.
        assert_eq!(map.statements[5].kind, StatementKind::Export);
    }

    #[test]
    fn each_statement_that_declares_a_name_has_it() {
        let source = "type Label = string\n\
                      const Label = 'a'\n\
                      interface App {}\n\
                      export class App {}\n\
                      function go() {}\n\
                      namespace go { export const a = 1 }\n\
                      enum Side { Left }\n\
                      enum Side { Right = 1 }\n\
                      class Card {}\n\
                      namespace Card { export interface Props {} }\n\
                      namespace Row { export namespace Of { type Cell = string } }\n\
                      function Row() {}\n\
                      namespace Both { export type Kind = string }\n\
                      namespace Both { export const kind = 'a' }\n";
        let map = map(source, &[]);
        let declares: Vec<BTreeSet<String>> = map
            .statements
            .iter()
            .map(|statement| statement.declares.clone())
            .collect();
        assert_eq!(
            declares,
            [
                names(&[]),
                names(&["Label"]),
                names(&[]),
                names(&["App"]),
                names(&["go"]),
                names(&["go"]),
                names(&["Side"]),
                names(&["Side"]),
                names(&["Card"]),
                names(&[]),
                names(&[]),
                names(&["Row"]),
                names(&[]),
                names(&["Both"]),
            ]
        );
    }

    #[test]
    fn a_signature_of_a_function_declares_nothing_and_exports_nothing() {
        for (export, name, exported) in [
            ("", "go", None),
            ("export ", "go", Some("go")),
            ("export default ", "go", Some("default")),
            ("export default ", "", Some("default")),
        ] {
            let source = format!(
                "{export}function {name}(a: string): string\n\
                 {export}function {name}(a: number): string\n\
                 {export}function {name}(a: any): string {{ return a }}\n"
            );
            let map = map(&source, &[]);
            let local = if name.is_empty() { DEFAULT } else { name };
            let kinds: Vec<_> = map.statements.iter().map(|it| it.kind).collect();
            assert_eq!(
                kinds,
                [
                    StatementKind::Inert,
                    StatementKind::Inert,
                    StatementKind::Declaration
                ],
                "{source}"
            );
            assert_eq!(map.statements[0].declares, names(&[]), "{source}");
            assert_eq!(map.statements[2].declares, names(&[local]), "{source}");
            let exports: Vec<_> = exported
                .map(|exported| Export::Local {
                    exported: exported.to_owned(),
                    local: local.to_owned(),
                })
                .into_iter()
                .collect();
            assert_eq!(map.exports, exports, "{source}");
        }
    }

    #[test]
    fn a_default_export_is_known_by_its_name_or_by_default() {
        let named = map("export default function show() {}\n", &[]);
        assert_eq!(named.statements[0].declares, names(&["show"]));
        assert_eq!(
            named.exports,
            [Export::Local {
                exported: "default".to_owned(),
                local: "show".to_owned()
            }]
        );
        let class = map("export default class App {}\n", &[]);
        assert_eq!(class.statements[0].declares, names(&["App"]));
        assert_eq!(
            class.exports,
            [Export::Local {
                exported: "default".to_owned(),
                local: "App".to_owned()
            }]
        );
        let anonymous = map("export default class {}\n", &[]);
        assert_eq!(anonymous.statements[0].declares, names(&[DEFAULT]));
        assert_eq!(
            anonymous.exports,
            [Export::Local {
                exported: "default".to_owned(),
                local: DEFAULT.to_owned()
            }]
        );
        let expression = map("export default { a: 1 }\n", &[]);
        assert_eq!(expression.statements[0].kind, StatementKind::Declaration);
        assert_eq!(expression.statements[0].declares, names(&[DEFAULT]));
        let identifier = map("const a = 1\nexport default a\n", &[]);
        assert_eq!(identifier.statements[1].kind, StatementKind::Export);
        assert_eq!(
            identifier.exports,
            [Export::Local {
                exported: "default".to_owned(),
                local: "a".to_owned()
            }]
        );
    }

    #[test]
    fn exported_declarations_export_every_name_they_declare() {
        let map = map(
            "export const { a, b } = { a: 1, b: 2 }\nexport function c() {}\n",
            &[],
        );
        assert_eq!(
            map.exports,
            [
                Export::Local {
                    exported: "a".to_owned(),
                    local: "a".to_owned()
                },
                Export::Local {
                    exported: "b".to_owned(),
                    local: "b".to_owned()
                },
                Export::Local {
                    exported: "c".to_owned(),
                    local: "c".to_owned()
                },
            ]
        );
    }

    #[test]
    fn ambient_and_type_declarations_never_run() {
        let map = map(
            "declare const config: string\ninterface A {}\nexport type B = A\n;\nexport default interface C {}\n",
            &[],
        );
        assert!(map
            .statements
            .iter()
            .all(|statement| statement.kind == StatementKind::Inert));
    }

    #[test]
    fn a_type_in_an_export_list_is_no_export() {
        let map = map(
            "const local = 1\ntype Shape = { a: 1 }\nexport { type Shape, local }\nexport { type Other, value } from './a'\n",
            &[],
        );
        assert_eq!(
            map.exports,
            [
                Export::Local {
                    exported: "local".to_owned(),
                    local: "local".to_owned()
                },
                Export::Named {
                    exported: "value".to_owned(),
                    specifier: "./a".to_owned(),
                    imported: "value".to_owned()
                },
            ]
        );
    }

    #[test]
    fn a_type_only_export_from_another_module_never_runs() {
        let map = map(
            "export type * from './types'\nexport type * as shapes from './shapes'\n",
            &[],
        );
        assert!(map.exports.is_empty());
        assert!(map
            .statements
            .iter()
            .all(|statement| statement.kind == StatementKind::Inert));
    }

    #[test]
    fn a_read_or_a_site_at_the_start_of_a_statement_counts() {
        let source = "import { label } from './label'\nlabel()\nintent('Save')\n";
        let sites = [Site::InlineIntent {
            call: range(source, "intent('Save')"),
            handle: 0,
            use_index: 0,
            assembles: false,
        }];
        let map = map(source, &sites);
        assert_eq!(read(&map.statements[1]), names(&["label"]));
        assert!(map.statements[2].site);
    }

    #[test]
    fn whatever_else_runs_is_another_statement() {
        let map = map(
            "console.log(1)\nif (globalThis.a) {}\nfor (;;) { break }\n",
            &[],
        );
        assert!(map
            .statements
            .iter()
            .all(|statement| statement.kind == StatementKind::Other));
    }

    #[test]
    fn a_need_for_a_localizer_spreads_through_reads_until_nothing_changes() {
        let source = "import { unread } from './inbox'\n\
                      import { clamp } from './clamp'\n\
                      const LIMIT = 99\n\
                      const greeting = mf2`Hello`\n\
                      function hello() { return intent(greeting) }\n\
                      function shout() { return hello() + '!' }\n\
                      function count(n: number) { return unread(clamp(n, LIMIT)) }\n\
                      export const both = [shout, count]\n\
                      export { LIMIT }\n\
                      console.log(LIMIT)\n";
        let sites = [Site::Mf2Declaration {
            range: range(source, "mf2`Hello`"),
            handle: 0,
        }];
        let map = map(source, &sites);
        let needs = map.needing(&names(&["unread"]));
        assert_eq!(
            needs,
            [false, false, false, true, true, true, true, true, false, false]
        );
        assert_eq!(
            map.needing_names(&names(&["unread"])),
            names(&["both", "count", "greeting", "hello", "shout", "unread"])
        );
        assert_eq!(map.exported_needing(&names(&["unread"])), names(&["both"]));
        // Without the imported name, `count` needs nothing.
        assert_eq!(
            map.needing(&BTreeSet::new()),
            [false, false, false, true, true, true, false, true, false, false]
        );
    }

    #[test]
    fn a_statement_that_runs_needs_one_when_it_reads_a_name_that_does() {
        let source = "import { label } from './label'\n\
                      document.title = label()\n\
                      const at = intent('Save')\n";
        let sites = [Site::InlineIntent {
            call: range(source, "intent('Save')"),
            handle: 0,
            use_index: 0,
            assembles: false,
        }];
        let map = map(source, &sites);
        assert_eq!(map.needing(&names(&["label"])), [false, true, true]);
    }

    fn links(entries: &[(&str, &[&str])]) -> Links {
        Links {
            needing: entries
                .iter()
                .map(|(specifier, needing)| ((*specifier).to_owned(), names(needing)))
                .collect(),
            declarations: BTreeMap::new(),
        }
    }

    #[test]
    fn an_import_needs_a_localizer_by_the_names_it_gives() {
        let map = map(
            "import show, { label, LIMIT } from './label'
import * as all from './label'
import { other } from './other'
",
            &[],
        );
        let links = links(&[("./label", &["default", "label"]), ("./other", &[])]);
        assert_eq!(
            links.imported_locals(&map),
            names(&["all.*", "all.default", "all.label", "label", "show"])
        );
        assert!(links.touches(&map));
        assert!(!Links::default().touches(&map));
    }

    #[test]
    fn a_name_that_is_no_identifier_needs_a_localizer_by_itself() {
        let map = map("import * as all from './label'\n", &[]);
        let links = links(&[("./label", &["*", "the label"])]);
        assert_eq!(
            links.imported_locals(&map),
            names(&["all.*", "all[\"*\"]", "all[\"the label\"]"])
        );
    }

    #[test]
    fn re_exports_pass_on_the_names_that_need_a_localizer() {
        let map = map(
            "export { label as shown, LIMIT } from './label'
export * from './all'
export * as space from './space'
",
            &[],
        );
        let links = links(&[
            ("./label", &["label"]),
            ("./all", &["default", "count"]),
            ("./space", &["inner"]),
        ]);
        assert_eq!(links.exported(&map), names(&["count", "shown"]));
        assert!(links.touches(&map));
        // A namespace re-export of a unit with such names is touched too.
        let space = super::UnitMap::of("export * as space from './space'\n", SourceType::ts(), &[])
            .unwrap();
        assert!(links.touches(&space));
        assert!(links.exported(&space).is_empty());
    }

    #[test]
    fn a_name_a_unit_exports_itself_shadows_export_all_whatever_it_needs() {
        let map = map(
            "export const label = 'plain'\nexport { LIMIT as count } from './other'\nexport * as shown from './space'\nexport * from './all'\n",
            &[],
        );
        let links = links(&[("./all", &["label", "count", "shown", "kept"])]);
        // The unit's own names need no Localizer, whatever `./all` gives
        // them, so only the name it passes on unshadowed does.
        assert_eq!(links.exported(&map), names(&["kept"]));
    }

    #[test]
    fn a_unit_exports_its_own_names_that_need_a_localizer() {
        let map = map(
            "import { label } from './label'\nexport function show() { return label() }\nexport const LIMIT = 1\nexport { label as passed }\n",
            &[],
        );
        let links = links(&[("./label", &["label"])]);
        assert_eq!(links.exported(&map), names(&["passed", "show"]));
    }

    #[test]
    fn a_unit_that_imports_nothing_that_needs_a_localizer_is_not_touched() {
        // Its own exports, and a unit whose names need none, ask lowering
        // for nothing.
        let map = map(
            "import { other } from './other'\nexport * from './other'\nexport const local = other\n",
            &[],
        );
        assert!(!links(&[("./other", &[])]).touches(&map));
    }

    #[test]
    fn an_imported_name_passed_on_needs_what_its_module_says() {
        let map = map(
            "import { label, LIMIT } from './label'\nexport { label, LIMIT }\nexport default label\n",
            &[],
        );
        assert_eq!(
            map.exported_needing(&names(&["label"])),
            names(&["default", "label"])
        );
    }

    #[test]
    fn a_top_level_const_names_the_handle_of_the_declaration_it_holds() {
        let source = "const a = mf2`A`\n\
                      export const b = (mf2`B`)\n\
                      export const c = mf2`C` as const\n\
                      let d = mf2`D`\n\
                      export let e = mf2`E`\n\
                      const f = 1\n\
                      function g() { const h = mf2`H` }\n";
        let sites: Vec<Site> = [
            ("mf2`A`", 0),
            ("mf2`B`", 1),
            ("mf2`C`", 2),
            ("mf2`D`", 3),
            ("mf2`E`", 4),
            ("mf2`H`", 5),
        ]
        .into_iter()
        .map(|(tag, handle)| Site::Mf2Declaration {
            range: range(source, tag),
            handle,
        })
        .collect();
        // Seen through parentheses and assertions; a `let` holds no shared
        // declaration, and a `const` inside a function is no top level.
        assert_eq!(
            map(source, &sites).declarations,
            BTreeMap::from([
                ("a".to_owned(), 0),
                ("b".to_owned(), 1),
                ("c".to_owned(), 2)
            ])
        );
    }
}
