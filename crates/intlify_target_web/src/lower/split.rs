// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! Splitting a unit's top level between what stays as written and what
//! moves into the application factory.
//!
//! Only the declarations that need a Localizer move, and each only in a form
//! whose evaluation runs no application code, so that evaluating it once for
//! each instance changes nothing the module does: a function declaration; a
//! class whose `extends` names a binding declared before it and that has no
//! static block, computed key, or decorator, and only such values as static
//! fields; or a `const` whose value is a function expression, an arrow
//! function that does not read `arguments`, an `mf2` tag, a literal, a name
//! imported or declared before it, an `intent()` without a parameter object,
//! one of these that a `noIntent()` keeps, or an object or array literal of
//! them. Everything else stays where it is written and is evaluated once,
//! with the module; a statement that runs then and reads a name that needs a
//! Localizer is refused.
//!
//! An import of a name that needs a Localizer becomes a namespace import of
//! its module, and each read of the name, a read from the instance of that
//! module for the same Localizer, made when the read is evaluated and called
//! without a receiver. The factory returns the module's exports that need a
//! Localizer; those it passes on from another unit are getters that read
//! that unit's instance in the same way.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::ops::Range;

use oxc_ast::ast::{
    ArrayExpressionElement, AssignmentTarget, AssignmentTargetProperty, BindingPattern,
    CallExpression, Class, ClassElement, Declaration, ExportDefaultDeclarationKind, Expression,
    ImportDeclaration, ImportDeclarationSpecifier, ObjectPropertyKind, Program, PropertyKind,
    Statement, UnaryOperator, VariableDeclaration, VariableDeclarationKind,
};
use oxc_ast::AstKind;
use oxc_semantic::{AstNodes, NodeId, Semantic};
use oxc_span::{GetSpan, Span};

use super::edit::{Edit, Part};
use super::map::{Export, ImportBinding, Links, StatementKind, UnitMap, DEFAULT};
use super::{failure, reads_arguments, unwrapped, Calls, LoweringFailure, Names, Site};

/// Which function has a Localizer when it runs: what a module runs at its top
/// has none.
const CALLED_THROUGH_ONE: &str =
    "that another module calls through a Localizer, such as `localizer.instantiate(page).render()`";

/// The name the lowered module exports its factory by.
pub(super) const FACTORY: &str = "createApplication";

/// Where a top-level statement goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Placement {
    /// It stays where it is written.
    Stay,
    /// It moves into the factory.
    Move,
    /// It is removed: an intrinsic import, or an export whose every name
    /// the factory returns.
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
    if map.exports.iter().any(|export| match export {
        Export::Local { exported, .. }
        | Export::Named { exported, .. }
        | Export::Namespace { exported, .. } => exported == FACTORY,
        Export::All { .. } => false,
    }) {
        return Err(failure(
            0,
            &format!("`{FACTORY}` is the name a lowered module exports its factory by, so the module may not export it"),
        ));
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
                    splitter.import(import)?;
                    Placement::Stay
                }
            }
            StatementKind::Declaration if needs[index] => {
                splitter.admit(statement, index)?;
                splitter.unexport(statement, names);
                Placement::Move
            }
            StatementKind::Other if needs[index] => {
                return Err(match facts.reads.iter().find(|name| needing.contains(*name)) {
                    Some(name) => failure(
                        statement.span().start,
                        &format!("this statement runs once, when the module is evaluated, and reads `{name}`, which needs a Localizer: move it into a function {CALLED_THROUGH_ONE}"),
                    ),
                    None => failure(
                        statement.span().start,
                        &format!("this statement runs once, when the module is evaluated, and formats a message: move it into a function {CALLED_THROUGH_ONE}"),
                    ),
                });
            }
            StatementKind::Export => splitter.export(statement),
            StatementKind::ReExport => {
                splitter.re_export(statement);
                Placement::Stay
            }
            StatementKind::Declaration | StatementKind::Other | StatementKind::Inert => {
                Placement::Stay
            }
        };
        placements.push(placement);
    }
    splitter.check_namespace_reads()?;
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
    Ok(Split {
        placements,
        edits: splitter.edits,
        returned: splitter.returned,
        bound,
    })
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
    /// The names of `needing` a specifier gives, if any.
    fn needing_of(&self, specifier: &str) -> Option<&BTreeSet<String>> {
        self.unit
            .links
            .needing
            .get(specifier)
            .filter(|names| !names.is_empty())
    }

    /// Give each specifier of a unit with names that need a Localizer the
    /// namespace it is read through: one its imports already bind, or a
    /// new one.
    fn name_namespaces(&mut self, names: &mut Names) {
        for import in &self.unit.map.imports {
            if self.needing_of(&import.specifier).is_none() {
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
            if self.needing_of(&specifier).is_some() && !self.namespaces.contains_key(&specifier) {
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
    fn import(&mut self, import: &ImportDeclaration<'_>) -> Result<(), LoweringFailure> {
        let specifier = import.source.value.as_str();
        let Some(needing) = self.needing_of(specifier).cloned() else {
            return Ok(());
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
            return Ok(());
        }
        if import.with_clause.is_some() {
            return Err(failure(
                import.span.start,
                "an import with attributes may not name a unit with names that need a Localizer",
            ));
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
        self.edits.push(Edit {
            range: span_range(import.span),
            parts: vec![Part::Text(text)],
        });
        Ok(())
    }

    /// Whether an import of the unit, or one an edit adds, binds the
    /// namespace of `specifier`.
    fn namespace_bound(&self, specifier: &str) -> bool {
        self.namespaces
            .get(specifier)
            .is_some_and(|(_, added)| !*added)
    }

    /// Check that a declaration that needs a Localizer takes a form that may
    /// move into the factory.
    fn admit(&self, statement: &Statement<'_>, index: usize) -> Result<(), LoweringFailure> {
        let before = self.declared_before(index);
        match statement {
            Statement::FunctionDeclaration(_) => Ok(()),
            Statement::ClassDeclaration(class) => admit_class(class, &before, self),
            Statement::VariableDeclaration(declaration) => self.admit_const(declaration, &before),
            Statement::ExportNamedDeclaration(export) => match &export.declaration {
                Some(Declaration::FunctionDeclaration(_)) => Ok(()),
                Some(Declaration::ClassDeclaration(class)) => admit_class(class, &before, self),
                Some(Declaration::VariableDeclaration(declaration)) => {
                    self.admit_const(declaration, &before)
                }
                _ => Err(unsupported_declaration(export.span.start)),
            },
            Statement::ExportDefaultDeclaration(export) => match &export.declaration {
                ExportDefaultDeclarationKind::FunctionDeclaration(_) => Ok(()),
                ExportDefaultDeclarationKind::ClassDeclaration(class) => {
                    admit_class(class, &before, self)
                }
                expression => match expression.as_expression() {
                    Some(expression) => self.admit_value(expression, &before),
                    None => Err(unsupported_declaration(export.span.start)),
                },
            },
            _ => Err(unsupported_declaration(statement.span().start)),
        }
    }

    /// Check that a `const` that needs a Localizer binds one name to a value
    /// whose evaluation runs no application code.
    fn admit_const(
        &self,
        declaration: &VariableDeclaration<'_>,
        before: &BTreeSet<String>,
    ) -> Result<(), LoweringFailure> {
        if declaration.kind != VariableDeclarationKind::Const {
            return Err(failure(
                declaration.span.start,
                "a `let` or `var` declaration that needs a Localizer may not be at the top level: declare it with `const`, or inside a function",
            ));
        }
        for declarator in &declaration.declarations {
            let (BindingPattern::BindingIdentifier(_), Some(init)) =
                (&declarator.id, &declarator.init)
            else {
                return Err(failure(
                    declarator.span.start,
                    "a top-level `const` that needs a Localizer binds one name to a value",
                ));
            };
            self.admit_value(init, before)?;
        }
        Ok(())
    }

    /// The names bound before the statement at `index`: every import, and
    /// what each earlier statement declares.
    fn declared_before(&self, index: usize) -> BTreeSet<String> {
        let map = self.unit.map;
        let mut before: BTreeSet<String> = map
            .imports
            .iter()
            .flat_map(|import| {
                import.bindings.iter().map(|binding| match binding {
                    ImportBinding::Named { local, .. }
                    | ImportBinding::Default { local }
                    | ImportBinding::Namespace { local } => local.clone(),
                })
            })
            .collect();
        for statement in &map.statements[..index] {
            before.extend(statement.declares.iter().cloned());
        }
        before
    }

    /// Check that evaluating `value` runs no application code.
    fn admit_value(
        &self,
        value: &Expression<'_>,
        before: &BTreeSet<String>,
    ) -> Result<(), LoweringFailure> {
        let refused = || {
            failure(
                value.span().start,
                &format!("a top-level declaration that needs a Localizer may hold only functions, arrow functions that do not read `arguments`, `mf2` tags, literals, names imported or declared before it, `intent()` without a parameter object, `noIntent()` of one of these, and objects and arrays of them: move anything else into a function, and call that inside one {CALLED_THROUGH_ONE}"),
            )
        };
        match unwrapped(value) {
            Expression::FunctionExpression(_)
            | Expression::StringLiteral(_)
            | Expression::NumericLiteral(_)
            | Expression::BigIntLiteral(_)
            | Expression::BooleanLiteral(_)
            | Expression::NullLiteral(_)
            | Expression::RegExpLiteral(_) => Ok(()),
            // `-1` is a number to whoever reads it.
            Expression::UnaryExpression(signed)
                if signed.operator == UnaryOperator::UnaryNegation
                    && matches!(
                        unwrapped(&signed.argument),
                        Expression::NumericLiteral(_) | Expression::BigIntLiteral(_)
                    ) =>
            {
                Ok(())
            }
            Expression::TemplateLiteral(template) if template.expressions.is_empty() => Ok(()),
            Expression::ArrowFunctionExpression(arrow) if !reads_arguments(arrow) => Ok(()),
            Expression::TaggedTemplateExpression(tag)
                if self.is_site(tag.span, |site| matches!(site, Site::Mf2Declaration { .. })) =>
            {
                Ok(())
            }
            Expression::Identifier(identifier) if before.contains(identifier.name.as_str()) => {
                Ok(())
            }
            Expression::CallExpression(call) => match self.kept(call) {
                Some(kept) => self.admit_value(kept, before),
                None => self.admit_call(call.span, value),
            },
            Expression::ObjectExpression(object) => {
                for property in &object.properties {
                    match property {
                        ObjectPropertyKind::ObjectProperty(property) if !property.computed => {
                            if property.kind == PropertyKind::Init {
                                self.admit_value(&property.value, before)?;
                            }
                        }
                        _ => return Err(refused()),
                    }
                }
                Ok(())
            }
            Expression::ArrayExpression(array) => {
                for element in &array.elements {
                    match element {
                        ArrayExpressionElement::SpreadElement(_) => return Err(refused()),
                        ArrayExpressionElement::Elision(_) => {}
                        element => {
                            if let Some(expression) = element.as_expression() {
                                self.admit_value(expression, before)?;
                            }
                        }
                    }
                }
                Ok(())
            }
            _ => Err(refused()),
        }
    }

    /// The value `call` keeps as written, when it is a `noIntent()`, which
    /// gives that value and runs nothing.
    fn kept<'x, 'n>(&self, call: &'x CallExpression<'n>) -> Option<&'x Expression<'n>> {
        let range = span_range(call.span);
        self.unit
            .sites
            .iter()
            .any(|site| matches!(site, Site::Exclusion { call } if *call == range))
            .then(|| call.arguments.first()?.as_expression())
            .flatten()
    }

    /// Check a call held by a declaration that moves: only an `intent()`
    /// without a parameter object, which formats once for each instance.
    fn admit_call(&self, span: Span, value: &Expression<'_>) -> Result<(), LoweringFailure> {
        let range = span_range(span);
        let site = self.unit.sites.iter().find(|site| match site {
            Site::InlineIntent { call, .. } | Site::DeclarationUse { call, .. } => *call == range,
            _ => false,
        });
        let parameterless = self
            .unit
            .calls
            .arguments(&range)
            .is_ok_and(|arguments| arguments.len() == 1);
        match site {
            Some(Site::InlineIntent {
                assembles: false, ..
            }) if parameterless => Ok(()),
            Some(Site::DeclarationUse {
                assembles: false, ..
            }) if parameterless && self.names_one_declaration(&range) => Ok(()),
            Some(_) => Err(failure(
                span.start,
                &format!("an `intent()` with a parameter object, an `intent()` choosing among declarations, or an `intentNodes()` may not be in a top-level declaration, where it would run for each Localizer: move it into a function, and call that inside one {CALLED_THROUGH_ONE}"),
            )),
            None => Err(failure(
                value.span().start,
                &format!("a top-level declaration that needs a Localizer may not call anything but `noIntent()` and an `intent()` without a parameter object: move the call into a function, and call that inside one {CALLED_THROUGH_ONE}"),
            )),
        }
    }

    /// Whether the use at `call` names its declaration directly, choosing
    /// none by a condition, which would run application code.
    fn names_one_declaration(&self, call: &Range<usize>) -> bool {
        self.unit
            .calls
            .names
            .get(&(call.start, call.end))
            .and_then(|names| names.first())
            .is_some_and(Option::is_some)
    }

    /// Whether one of the sites satisfying `kind` lies exactly at `span`.
    fn is_site(&self, span: Span, kind: impl Fn(&Site) -> bool) -> bool {
        let range = span_range(span);
        self.unit.sites.iter().any(|site| {
            kind(site)
                && match site {
                    Site::Mf2Declaration { range: at, .. } => *at == range,
                    _ => false,
                }
        })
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
                            self.edits.push(Edit {
                                range: at..at,
                                parts: vec![Part::Text(name.clone())],
                            });
                            self.default_name = Some(name);
                        }
                    }
                    ExportDefaultDeclarationKind::ClassDeclaration(class) => {
                        self.edits
                            .push(Edit::removal(start..class.span.start as usize));
                        if class.id.is_none() {
                            let name = names.fresh("defaultExport");
                            // After the keyword `class`.
                            let at = class.span.start as usize + "class".len();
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
                    self.edits.push(Edit {
                        range: span_range(export.span),
                        parts: vec![Part::Text(format!("export {{ {} }}", kept.join(", ")))],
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
        let Some(needing) = self.needing_of(specifier).cloned() else {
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
            }
            _ => text.push_str(&source[span_range(span)]),
        }
        self.edits.push(Edit {
            range: span_range(span),
            parts: vec![Part::Text(text)],
        });
    }

    /// Refuse what takes a name that needs a Localizer out of a namespace
    /// import, which the lowered module no longer exports, and what may take
    /// one: a computed name, and the rest of the names.
    fn check_namespace_reads(&self) -> Result<(), LoweringFailure> {
        let scoping = self.unit.semantic.scoping();
        let nodes = self.unit.semantic.nodes();
        for import in &self.unit.map.imports {
            let Some(needing) = self.needing_of(&import.specifier) else {
                continue;
            };
            let unit = &import.specifier;
            for binding in &import.bindings {
                let ImportBinding::Namespace { local } = binding else {
                    continue;
                };
                let Some(symbol) =
                    scoping.get_binding(scoping.root_scope_id(), local.as_str().into())
                else {
                    continue;
                };
                for reference in scoping.get_resolved_references(symbol) {
                    if !reference.is_value() {
                        continue;
                    }
                    for (taken, at) in taken_from(nodes, reference.node_id()) {
                        let reason = match taken {
                            Taken::Name(name) if !needing.contains(&*name) => continue,
                            Taken::Name(name) => {
                                let import = import_of_name(&name, unit);
                                format!("`{name}` needs a Localizer: import it by name, `{import}`, rather than read it from a namespace")
                            }
                            Taken::Computed => format!("`{local}` names a unit with names that need a Localizer, so its members may not be read by a computed name"),
                            Taken::Others => format!("`{local}` names a unit with names that need a Localizer, so its members may not be taken together: take each by its name"),
                        };
                        return Err(failure(at, &reason));
                    }
                }
            }
        }
        Ok(())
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
                for name in self.needing_of(specifier).into_iter().flatten() {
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

/// Check that evaluating a class that moves runs no application code.
fn admit_class(
    class: &Class<'_>,
    before: &BTreeSet<String>,
    splitter: &Splitter<'_, '_, '_>,
) -> Result<(), LoweringFailure> {
    let refused = |at: u32| {
        failure(
            at,
            &format!("a top-level class that needs a Localizer may extend only a name imported or declared before it, and may have no static block, computed key, or decorator, and only such values as static fields as a top-level `const` that needs a Localizer may hold: declare any other class, such as a custom element, in a function {CALLED_THROUGH_ONE}"),
        )
    };
    if !class.decorators.is_empty() {
        return Err(refused(class.span.start));
    }
    if let Some(parent) = &class.super_class {
        match unwrapped(parent) {
            Expression::Identifier(identifier) if before.contains(identifier.name.as_str()) => {}
            _ => return Err(refused(parent.span().start)),
        }
    }
    for element in &class.body.body {
        match element {
            ClassElement::StaticBlock(block) => return Err(refused(block.span.start)),
            ClassElement::MethodDefinition(method) => {
                if method.computed || !method.decorators.is_empty() {
                    return Err(refused(method.span.start));
                }
            }
            ClassElement::PropertyDefinition(property) => {
                if property.computed || !property.decorators.is_empty() {
                    return Err(refused(property.span.start));
                }
                if property.r#static {
                    if let Some(value) = &property.value {
                        splitter.admit_value(value, before)?;
                    }
                }
            }
            ClassElement::AccessorProperty(property) => {
                if property.computed || !property.decorators.is_empty() {
                    return Err(refused(property.span.start));
                }
                if property.r#static {
                    if let Some(value) = &property.value {
                        splitter.admit_value(value, before)?;
                    }
                }
            }
            ClassElement::TSIndexSignature(_) => {}
        }
    }
    Ok(())
}

fn unsupported_declaration(at: u32) -> LoweringFailure {
    failure(
        at,
        "only a function, a class, or a `const` may need a Localizer at the top level",
    )
}

/// What code takes out of a namespace.
enum Taken<'a> {
    /// The export of this name.
    Name(Cow<'a, str>),
    /// The export of a name made when the code runs.
    Computed,
    /// Every export but those taken by their names.
    Others,
}

impl<'a> Taken<'a> {
    /// The export of `name`, which is none where the code makes it.
    fn by(name: Option<Cow<'a, str>>) -> Self {
        name.map_or(Self::Computed, Self::Name)
    }
}

/// What the code around `given`, a read of a namespace, takes out of it, and
/// where: by reading a member, by taking it apart, by spreading it, or by
/// asking for its names. What [`gives_on`] the same namespace is seen
/// through.
///
/// What is taken once the namespace is in a variable, an object, or an array,
/// or once a function has it, is not here.
fn taken_from<'a>(nodes: &AstNodes<'a>, given: NodeId) -> Vec<(Taken<'a>, u32)> {
    let start = nodes.kind(given).span().start;
    let mut taken = Vec::new();
    let mut value = given;
    loop {
        let span = nodes.kind(value).span();
        let user = nodes.parent_id(value);
        match nodes.kind(user) {
            user if gives_on(user, span) => {}
            AstKind::AssignmentExpression(assigned) => {
                taken_by_target(&assigned.left, &mut taken);
            }
            user => {
                match user {
                    AstKind::StaticMemberExpression(member) => {
                        taken.push((Taken::Name(member.property.name.as_str().into()), start));
                    }
                    AstKind::ComputedMemberExpression(member) if member.object.span() == span => {
                        let name = member.static_property_name();
                        taken.push((Taken::by(name.map(|name| name.as_str().into())), start));
                    }
                    AstKind::VariableDeclarator(declared) => {
                        taken_by_pattern(&declared.id, &mut taken);
                    }
                    AstKind::FormalParameter(parameter) => {
                        taken_by_pattern(&parameter.pattern, &mut taken);
                    }
                    AstKind::AssignmentPattern(default) => {
                        taken_by_pattern(&default.left, &mut taken);
                    }
                    AstKind::AssignmentTargetWithDefault(default) => {
                        taken_by_target(&default.binding, &mut taken);
                    }
                    // `{ ...namespace }`, and `for (const name in namespace)`.
                    AstKind::SpreadElement(_) | AstKind::ForInStatement(_) => {
                        taken.push((Taken::Others, start));
                    }
                    AstKind::BinaryExpression(asked)
                        if asked.operator.is_in() && asked.right.span() == span =>
                    {
                        taken.push((Taken::by(written_name(&asked.left)), start));
                    }
                    // `import show = namespace.show`.
                    AstKind::TSQualifiedName(member) => {
                        taken.push((Taken::Name(member.right.name.as_str().into()), start));
                    }
                    _ => {}
                }
                return taken;
            }
        }
        value = user;
    }
}

/// Whether the value of `user` may be the namespace that its part at `given`
/// is. A namespace is an object, so what follows it is the value of an `&&`,
/// and a condition only asks whether it is there. It is no promise either, so
/// `await` gives it as it is, unless the module exports a function `then`,
/// which would keep an `import()` from giving the module too.
fn gives_on(user: AstKind<'_>, given: Span) -> bool {
    match user {
        AstKind::ParenthesizedExpression(_)
        | AstKind::TSAsExpression(_)
        | AstKind::TSSatisfiesExpression(_)
        | AstKind::TSNonNullExpression(_)
        | AstKind::TSTypeAssertion(_)
        | AstKind::AwaitExpression(_) => true,
        AstKind::LogicalExpression(chosen) => {
            !(chosen.operator.is_and() && chosen.left.span() == given)
        }
        AstKind::ConditionalExpression(chosen) => chosen.test.span() != given,
        AstKind::SequenceExpression(sequence) => sequence
            .expressions
            .last()
            .is_some_and(|last| last.span() == given),
        _ => false,
    }
}

/// The name `expression` writes, or none where the code makes it.
fn written_name<'a>(expression: &Expression<'a>) -> Option<Cow<'a, str>> {
    match expression.get_inner_expression() {
        Expression::StringLiteral(name) => Some(name.value.as_str().into()),
        Expression::TemplateLiteral(name) => name.single_quasi().map(|name| name.as_str().into()),
        _ => None,
    }
}

/// Add what `pattern` takes out of the namespace it is given.
fn taken_by_pattern<'a>(pattern: &BindingPattern<'a>, taken: &mut Vec<(Taken<'a>, u32)>) {
    let BindingPattern::ObjectPattern(pattern) = pattern else {
        return;
    };
    for property in &pattern.properties {
        taken.push((Taken::by(property.key.static_name()), property.span.start));
    }
    if let Some(rest) = &pattern.rest {
        taken.push((Taken::Others, rest.span.start));
    }
}

/// Add what an assignment to `target` takes out of the namespace it is given.
fn taken_by_target<'a>(target: &AssignmentTarget<'a>, taken: &mut Vec<(Taken<'a>, u32)>) {
    let AssignmentTarget::ObjectAssignmentTarget(pattern) = target else {
        return;
    };
    for property in &pattern.properties {
        let name = match property {
            AssignmentTargetProperty::AssignmentTargetPropertyIdentifier(property) => {
                Some(property.binding.name.as_str().into())
            }
            AssignmentTargetProperty::AssignmentTargetPropertyProperty(property) => {
                property.name.static_name()
            }
        };
        taken.push((Taken::by(name), property.span().start));
    }
    if let Some(rest) = &pattern.rest {
        taken.push((Taken::Others, rest.span.start));
    }
}

/// The import of `name`, an export of `unit`, by its name.
fn import_of_name(name: &str, unit: &str) -> String {
    match name {
        "default" => format!("import name from '{unit}'"),
        name if is_identifier(name) => format!("import {{ {name} }} from '{unit}'"),
        name => format!("import {{ {} as name }} from '{unit}'", key(name)),
    }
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
fn key(name: &str) -> String {
    if is_identifier(name) {
        name.to_owned()
    } else {
        serde_json::to_string(name).expect("a string serializes")
    }
}

/// `name` as a member access.
fn member_access(name: &str) -> String {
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
fn is_identifier(name: &str) -> bool {
    let mut characters = name.chars();
    characters
        .next()
        .is_some_and(|first| first == '_' || first == '$' || first.is_ascii_alphabetic())
        && characters.all(|character| {
            character == '_' || character == '$' || character.is_ascii_alphanumeric()
        })
}

fn span_range(span: Span) -> Range<usize> {
    span.start as usize..span.end as usize
}
