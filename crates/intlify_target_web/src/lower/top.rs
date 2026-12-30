// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! What the top level of a unit may not hold.
//!
//! A lowered module makes what needs a Localizer anew for each one, in its
//! factory, and evaluates everything else once, when it is loaded. So a
//! statement that needs a Localizer is refused, since it runs where there is
//! none, and a declaration that needs one may run no application code when it
//! is evaluated: it is a function declaration; a class whose `extends` names a
//! binding declared before it and that has no static block, computed key, or
//! decorator, and only such values as static fields; or a `const` that binds
//! one name to a function expression, an arrow function that does not read
//! `arguments`, an `mf2` tag, a literal, a name imported or declared before
//! it, an `intent()` without a parameter object, one of these that a
//! `noIntent()` keeps, or an object or array literal of them. A name it holds
//! may not be given another value later, which it would have in the factory.
//!
//! The lowered module does not export a name that needs a Localizer, so code
//! reads one by an import of it, and not from the namespace of its unit; and
//! where it has a factory, the name it exports that by is taken.
//!
//! Every such place is found, for a reader to be told of all of them at once.

use std::collections::{BTreeSet, HashMap};
use std::fmt;
use std::ops::Range;

use oxc_ast::ast::{
    ArrayExpressionElement, BindingPattern, CallExpression, Class, ClassElement, Declaration,
    ExportDefaultDeclarationKind, Expression, ObjectPropertyKind, Statement, UnaryOperator,
    VariableDeclaration, VariableDeclarationKind,
};
use oxc_ast::AstKind;
use oxc_span::{GetSpan, Span};

use super::map::{ImportBinding, StatementKind};
use super::split::{is_identifier, key, span_range, Unit, FACTORY};
use super::taken::{taken_from, Taken};
use super::{reads_arguments, unwrapped, LoweringFailure, Site};

/// Something at the top level of a module that lowering refuses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    /// Where it is, by byte range.
    pub range: Range<usize>,
    /// What is refused there.
    pub refused: Refused,
}

/// What lowering refuses at the top level of a module.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refused {
    /// A statement that needs a Localizer: it runs when the module is loaded,
    /// where there is none.
    Statement(Need),
    /// What a declaration that needs a Localizer runs when it is evaluated,
    /// which is once for each Localizer; or the whole of a declaration whose
    /// form cannot move.
    Declaration {
        /// Why the declaration needs a Localizer.
        need: Need,
        /// Whether that is in the range refused, rather than elsewhere in the
        /// declaration.
        within: bool,
        /// Each other part of the declaration that runs so, by byte range, in
        /// the order of the source.
        others: Vec<Range<usize>>,
    },
    /// An import with attributes of a name that needs a Localizer.
    Attributes,
    /// A name that needs a Localizer, taken out of the namespace of its unit,
    /// with the import that gives it; or none, where the code makes the name,
    /// or takes every one.
    Namespace(Option<String>),
    /// An export of the name the lowered module exports its factory by.
    Factory,
}

/// Why something needs a Localizer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Need {
    /// It holds a message.
    Message,
    /// It reads this name, which needs one.
    Name(String),
}

impl fmt::Display for Need {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Message => f.write_str("holds a message"),
            Self::Name(name) => write!(f, "reads `{name}`"),
        }
    }
}

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Statement(need) => write!(
                f,
                "a statement at the top level {need}, and runs where there is no Localizer"
            ),
            Self::Declaration { need, .. } => write!(
                f,
                "a declaration at the top level {need}, and would run this for each Localizer"
            ),
            Self::Attributes => {
                f.write_str("an import of a name that needs a Localizer has attributes")
            }
            Self::Namespace(Some(import)) => write!(
                f,
                "a name that needs a Localizer is taken out of a namespace: write `{import}`"
            ),
            Self::Namespace(None) => f.write_str(
                "a name that needs a Localizer may be taken out of a namespace: import each by its name",
            ),
            Self::Factory => write!(
                f,
                "`{FACTORY}` is the name a lowered module exports its factory by"
            ),
        }
    }
}

impl From<Refusal> for LoweringFailure {
    fn from(refusal: Refusal) -> Self {
        Self {
            at: refusal.range.start,
            reason: refusal.refused.to_string(),
        }
    }
}

/// What lowering refuses at the top level of `unit`, in the order of the
/// source, where `needs` says which of its statements need a Localizer, and
/// `needing` holds the names that do.
pub(super) fn refusals(
    unit: &Unit<'_, '_>,
    needs: &[bool],
    needing: &BTreeSet<String>,
) -> Vec<Refusal> {
    let top = Top::new(unit, needing);
    let mut found = Vec::new();
    for (index, statement) in unit.program.body.iter().enumerate() {
        let facts = &unit.map.statements[index];
        match facts.kind {
            StatementKind::Import if top.has_attributes(statement) => found.push(Refusal {
                range: facts.range.clone(),
                refused: Refused::Attributes,
            }),
            StatementKind::Declaration if needs[index] => {
                let mut parts = top.kept_back(statement, index).into_iter();
                if let Some(first) = parts.next() {
                    let range = span_range(first);
                    let (need, within) = top.need(index, &range);
                    found.push(Refusal {
                        range,
                        refused: Refused::Declaration {
                            need,
                            within,
                            others: parts.map(span_range).collect(),
                        },
                    });
                }
            }
            StatementKind::Other if needs[index] => {
                let (need, _) = top.need(index, &facts.range);
                found.push(Refusal {
                    range: facts.range.clone(),
                    refused: Refused::Statement(need),
                });
            }
            _ => {}
        }
    }
    found.extend(top.namespace_reads());
    // A module has a factory where something in it needs a Localizer, or where
    // it exports a name that does.
    if needs.contains(&true) || !unit.links.exported_needing(unit.map, needing).is_empty() {
        found.extend(top.factory_names());
    }
    found.sort_by_key(|refusal| refusal.range.start);
    found
}

/// What checking the top level of a unit reads.
struct Top<'u, 's, 'a> {
    unit: &'u Unit<'s, 'a>,
    /// The names that need a Localizer.
    needing: &'u BTreeSet<String>,
    /// Each site by its range.
    sites: HashMap<(usize, usize), &'s Site>,
    /// Where each message is formatted or declared, in order.
    messages: Vec<usize>,
    /// The statement that declares each name; none for an import, which is
    /// there before every statement.
    declared: HashMap<&'s str, Option<usize>>,
}

impl<'u, 's, 'a> Top<'u, 's, 'a> {
    fn new(unit: &'u Unit<'s, 'a>, needing: &'u BTreeSet<String>) -> Self {
        let map = unit.map;
        let imported = map.imports.iter().flat_map(|import| &import.bindings);
        let statements = map.statements.iter().enumerate();
        let declared = imported
            .map(|binding| (binding.local(), None))
            // The first of several that declare a name is what binds it.
            .chain(statements.rev().flat_map(|(index, statement)| {
                let names = statement.declares.iter();
                names.map(move |name| (name.as_str(), Some(index)))
            }));
        let mut messages: Vec<usize> = unit.sites.iter().filter_map(Site::message_at).collect();
        messages.sort_unstable();
        let sites = unit.sites.iter().map(|site| {
            let range = site.range();
            ((range.start, range.end), site)
        });
        Self {
            unit,
            needing,
            sites: sites.collect(),
            messages,
            declared: declared.collect(),
        }
    }

    /// The site at `span`, exactly.
    fn site(&self, span: Span) -> Option<&'s Site> {
        let range = span_range(span);
        self.sites.get(&(range.start, range.end)).copied()
    }

    /// Why the statement at `index` needs a Localizer, by what `part` of it
    /// holds where that has a need of its own, and whether it has.
    fn need(&self, index: usize, part: &Range<usize>) -> (Need, bool) {
        let facts = &self.unit.map.statements[index];
        let need = |range: &Range<usize>| {
            let next = self.messages.partition_point(|at| *at < range.start);
            if self.messages.get(next).is_some_and(|at| *at < range.end) {
                return Some(Need::Message);
            }
            let reads = facts.reads.iter();
            reads
                .filter(|(name, at)| range.contains(*at) && self.needing.contains(*name))
                .min_by_key(|(_, at)| **at)
                .map(|(name, _)| Need::Name(name.trim_end_matches(".*").to_owned()))
        };
        // One without a need of its own shares a name with one that has.
        let shared = || {
            let statements = self.unit.map.statements.iter().enumerate();
            let others = statements.filter(|(at, _)| *at != index);
            let name = facts.declares.iter().find(|name| {
                let mut others = others.clone();
                others.any(|(_, other)| other.declares.contains(*name))
            });
            name.map_or(Need::Message, |name| Need::Name(name.clone()))
        };
        need(part).map_or_else(
            || (need(&facts.range).unwrap_or_else(shared), false),
            |need| (need, true),
        )
    }

    /// Whether `statement` imports a name that needs a Localizer with
    /// attributes, which the import of a namespace in its place would lose.
    fn has_attributes(&self, statement: &Statement<'_>) -> bool {
        let Statement::ImportDeclaration(import) = statement else {
            return false;
        };
        let mut names = import.specifiers.iter().flatten();
        import.with_clause.is_some()
            && names.any(|name| self.needing.contains(name.local().name.as_str()))
    }

    /// What keeps a declaration that needs a Localizer from moving into the
    /// factory, in the order of the source: each part of it that runs
    /// application code, or the whole of one of a form that may not move.
    fn kept_back(&self, statement: &Statement<'_>, index: usize) -> Vec<Span> {
        let mut found = Vec::new();
        match statement {
            Statement::FunctionDeclaration(_) => {}
            Statement::ClassDeclaration(class) => self.check_class(class, index, &mut found),
            Statement::VariableDeclaration(declaration) => {
                self.check_const(declaration, index, &mut found);
            }
            Statement::ExportNamedDeclaration(export) => match &export.declaration {
                Some(Declaration::FunctionDeclaration(_)) => {}
                Some(Declaration::ClassDeclaration(class)) => {
                    self.check_class(class, index, &mut found);
                }
                Some(Declaration::VariableDeclaration(declaration)) => {
                    self.check_const(declaration, index, &mut found);
                }
                _ => found.push(export.span),
            },
            Statement::ExportDefaultDeclaration(export) => match &export.declaration {
                ExportDefaultDeclarationKind::FunctionDeclaration(_) => {}
                ExportDefaultDeclarationKind::ClassDeclaration(class) => {
                    self.check_class(class, index, &mut found);
                }
                expression => match expression.as_expression() {
                    Some(expression) => self.check_value(expression, index, &mut found),
                    None => found.push(export.span),
                },
            },
            _ => found.push(statement.span()),
        }
        found
    }

    /// Note what keeps a `const` that needs a Localizer from moving: each name
    /// is bound by itself, to a value whose evaluation runs no application
    /// code.
    fn check_const(
        &self,
        declaration: &VariableDeclaration<'_>,
        index: usize,
        found: &mut Vec<Span>,
    ) {
        if declaration.kind != VariableDeclarationKind::Const {
            found.push(declaration.span);
            return;
        }
        for declarator in &declaration.declarations {
            match (&declarator.id, &declarator.init) {
                (BindingPattern::BindingIdentifier(_), Some(init)) => {
                    self.check_value(init, index, found);
                }
                _ => found.push(declarator.span),
            }
        }
    }

    /// Whether `name` is bound before the statement at `index`, by an import
    /// or an earlier statement, and has the same value from then on.
    fn is_settled_before(&self, name: &str, index: usize) -> bool {
        let declared = self.declared.get(name);
        declared.is_some_and(|at| at.is_none_or(|at| at < index)) && !self.changes(name, index)
    }

    /// Whether `name` may be given another value once the statement at `index`
    /// has read it: by that one or a later one, which may declare a `var`
    /// again, or by a function or a class, which may do so at any time.
    fn changes(&self, name: &str, index: usize) -> bool {
        let scoping = self.unit.semantic.scoping();
        let nodes = self.unit.semantic.nodes();
        let Some(symbol) = scoping.get_binding(scoping.root_scope_id(), name.into()) else {
            return false;
        };
        let start = self.unit.map.statements[index].range.start;
        let mut declarations = scoping.symbol_redeclarations(symbol).iter();
        let is_declared_again = declarations.any(|again| {
            again.flags.is_function_scoped_declaration() && again.span.start as usize >= start
        });
        if is_declared_again {
            return true;
        }
        let writes = scoping.get_resolved_references(symbol);
        writes.filter(|write| write.is_write()).any(|write| {
            let id = write.node_id();
            nodes.kind(id).span().start as usize >= start
                || nodes.ancestor_kinds(id).any(|kind| {
                    matches!(
                        kind,
                        AstKind::Function(_)
                            | AstKind::ArrowFunctionExpression(_)
                            | AstKind::Class(_)
                    )
                })
        })
    }

    /// Note each part of `value`, of the statement at `index`, that runs
    /// application code when it is evaluated.
    fn check_value(&self, value: &Expression<'_>, index: usize, found: &mut Vec<Span>) {
        let runs_nothing = match unwrapped(value) {
            Expression::FunctionExpression(_)
            | Expression::StringLiteral(_)
            | Expression::NumericLiteral(_)
            | Expression::BigIntLiteral(_)
            | Expression::BooleanLiteral(_)
            | Expression::NullLiteral(_)
            | Expression::RegExpLiteral(_) => true,
            // `-1` is a number to whoever reads it, and so is `+1`.
            Expression::UnaryExpression(signed) => matches!(
                (signed.operator, unwrapped(&signed.argument)),
                (
                    UnaryOperator::UnaryNegation | UnaryOperator::UnaryPlus,
                    Expression::NumericLiteral(_),
                ) | (UnaryOperator::UnaryNegation, Expression::BigIntLiteral(_))
            ),
            Expression::TemplateLiteral(template) => template.expressions.is_empty(),
            Expression::ArrowFunctionExpression(arrow) => !reads_arguments(arrow),
            Expression::TaggedTemplateExpression(tag) => {
                matches!(self.site(tag.span), Some(Site::Mf2Declaration { .. }))
            }
            Expression::Identifier(identifier) => {
                self.is_settled_before(identifier.name.as_str(), index)
            }
            Expression::CallExpression(call) => match self.kept(call) {
                Some(kept) => return self.check_value(kept, index, found),
                None => self.formats_alone(call),
            },
            Expression::ObjectExpression(object) => {
                for property in &object.properties {
                    match property {
                        // A getter and a setter are functions.
                        ObjectPropertyKind::ObjectProperty(property) if !property.computed => {
                            self.check_value(&property.value, index, found);
                        }
                        property => found.push(property.span()),
                    }
                }
                true
            }
            Expression::ArrayExpression(array) => {
                for element in &array.elements {
                    if let ArrayExpressionElement::SpreadElement(spread) = element {
                        found.push(spread.span);
                    } else if let Some(element) = element.as_expression() {
                        self.check_value(element, index, found);
                    }
                }
                true
            }
            _ => false,
        };
        if !runs_nothing {
            found.push(value.span());
        }
    }

    /// The value `call` keeps as written, when it is a `noIntent()`, which
    /// gives that value and runs nothing.
    fn kept<'x, 'n>(&self, call: &'x CallExpression<'n>) -> Option<&'x Expression<'n>> {
        matches!(self.site(call.span), Some(Site::Exclusion { .. }))
            .then(|| call.arguments.first()?.as_expression())
            .flatten()
    }

    /// Whether `call` is an `intent()` that formats one message and does
    /// nothing else: it has no parameter object, whose values application code
    /// may make, and it holds its message or names the one declaration of it.
    fn formats_alone(&self, call: &CallExpression<'_>) -> bool {
        let range = span_range(call.span);
        let is_alone = || {
            let arguments = self.unit.calls.arguments(&range);
            arguments.is_ok_and(|arguments| arguments.len() == 1)
        };
        match self.site(call.span) {
            Some(Site::InlineIntent { assembles, .. }) => !assembles && is_alone(),
            Some(Site::DeclarationUse { assembles, .. }) => {
                !assembles && is_alone() && self.names_one_declaration(&range)
            }
            _ => false,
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

    /// Note each part of `class`, of the statement at `index`, that runs
    /// application code when the class is made.
    fn check_class(&self, class: &Class<'_>, index: usize, found: &mut Vec<Span>) {
        found.extend(class.decorators.iter().map(|decorator| decorator.span));
        if let Some(parent) = &class.super_class {
            match unwrapped(parent) {
                Expression::Identifier(identifier)
                    if self.is_settled_before(identifier.name.as_str(), index) => {}
                _ => found.push(parent.span()),
            }
        }
        for element in &class.body.body {
            // Whether its key or a decorator of it runs, and what a static field
            // is given.
            let (runs, value) = match element {
                ClassElement::StaticBlock(block) => {
                    found.push(block.span);
                    continue;
                }
                ClassElement::MethodDefinition(method) => {
                    (method.computed || !method.decorators.is_empty(), None)
                }
                ClassElement::PropertyDefinition(property) => (
                    property.computed || !property.decorators.is_empty(),
                    property.value.as_ref().filter(|_| property.r#static),
                ),
                ClassElement::AccessorProperty(property) => (
                    property.computed || !property.decorators.is_empty(),
                    property.value.as_ref().filter(|_| property.r#static),
                ),
                ClassElement::TSIndexSignature(_) => continue,
            };
            if runs {
                found.push(element.span());
            } else if let Some(value) = value {
                self.check_value(value, index, found);
            }
        }
    }

    /// Each place that takes a name that needs a Localizer out of a namespace
    /// import, whose unit no longer exports it once lowered, or that may take
    /// one: by a name the code makes, or with the rest of the names.
    fn namespace_reads(&self) -> Vec<Refusal> {
        let scoping = self.unit.semantic.scoping();
        let nodes = self.unit.semantic.nodes();
        let mut found = Vec::new();
        for import in &self.unit.map.imports {
            let Some(needing) = self.unit.needing_of(&import.specifier) else {
                continue;
            };
            for binding in &import.bindings {
                let ImportBinding::Namespace { local } = binding else {
                    continue;
                };
                let Some(symbol) =
                    scoping.get_binding(scoping.root_scope_id(), local.as_str().into())
                else {
                    continue;
                };
                let reads = scoping
                    .get_resolved_references(symbol)
                    .filter(|reference| reference.is_value());
                for (taken, at) in reads.flat_map(|read| taken_from(nodes, read.node_id())) {
                    let import = match taken {
                        Taken::Name(name) if !needing.contains(&*name) => continue,
                        Taken::Name(name) => Some(import_of_name(&name, &import.specifier)),
                        Taken::Computed | Taken::Others => None,
                    };
                    found.push(Refusal {
                        range: span_range(at),
                        refused: Refused::Namespace(import),
                    });
                }
            }
        }
        found
    }

    /// Each place that exports the name the lowered module exports its factory
    /// by.
    fn factory_names(&self) -> Vec<Refusal> {
        let mut found = Vec::new();
        let mut refuse = |at: Span| {
            found.push(Refusal {
                range: span_range(at),
                refused: Refused::Factory,
            });
        };
        let statements = &self.unit.map.statements;
        for (statement, facts) in self.unit.program.body.iter().zip(statements) {
            match statement {
                Statement::ExportNamedDeclaration(export) if export.export_kind.is_value() => {
                    if export.declaration.is_some() && facts.declares.contains(FACTORY) {
                        refuse(export.span);
                    }
                    for specifier in &export.specifiers {
                        if specifier.export_kind.is_value() && specifier.exported.name() == FACTORY
                        {
                            refuse(specifier.span);
                        }
                    }
                }
                Statement::ExportAllDeclaration(export) if export.export_kind.is_value() => {
                    let exported = export.exported.as_ref();
                    if exported.is_some_and(|exported| exported.name() == FACTORY) {
                        refuse(export.span);
                    }
                }
                _ => {}
            }
        }
        found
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

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use oxc_span::SourceType;

    use super::super::map::Links;
    use super::super::refusals;
    use super::{Need, Refused, Site};

    /// The sites of `source`: each `intent()`, `intentNodes()` and
    /// `noIntent()`, whose strings hold no parenthesis, and each `mf2` tag.
    fn sites(source: &str) -> Vec<Site> {
        let mut found = Vec::new();
        for (name, assembles) in [("intent(", false), ("intentNodes(", true)] {
            for (start, _) in source.match_indices(name) {
                let call = start..closed(source, start);
                found.push(if source[start + name.len()..].starts_with(['\'', '`']) {
                    Site::InlineIntent {
                        call,
                        handle: 0,
                        use_index: 0,
                        assembles,
                    }
                } else {
                    Site::DeclarationUse {
                        call,
                        use_index: 0,
                        assembles,
                    }
                });
            }
        }
        for (start, _) in source.match_indices("noIntent(") {
            let call = start..closed(source, start);
            found.push(Site::Exclusion { call });
        }
        for (start, _) in source.match_indices("mf2`") {
            let text = start + "mf2`".len();
            let end = text + source[text..].find('`').expect("the tag is closed") + 1;
            found.push(Site::Mf2Declaration {
                range: start..end,
                handle: 0,
            });
        }
        found
    }

    /// The offset after the call that starts at `start`.
    fn closed(source: &str, start: usize) -> usize {
        let mut depth = 0;
        for (at, ch) in source[start..].char_indices() {
            match ch {
                '(' => depth += 1,
                ')' if depth == 1 => return start + at + 1,
                ')' => depth -= 1,
                _ => {}
            }
        }
        panic!("the call is not closed");
    }

    /// The text of each place refused in `source`, whose specifiers name units
    /// that export `needing`, and what is refused there.
    fn found(source: &str, needing: &[(&str, &[&str])]) -> Vec<(String, Refused)> {
        let names = |names: &[&str]| names.iter().map(|name| (*name).to_owned()).collect();
        let links = Links {
            needing: needing
                .iter()
                .map(|(specifier, given)| ((*specifier).to_owned(), names(given)))
                .collect(),
            declarations: BTreeMap::new(),
        };
        refusals(source, SourceType::ts(), &sites(source), &links)
            .expect("the source parses")
            .into_iter()
            .map(|refusal| (source[refusal.range].to_owned(), refusal.refused))
            .collect()
    }

    fn reads(name: &str) -> Need {
        Need::Name(name.to_owned())
    }

    #[test]
    fn a_statement_that_needs_a_localizer_is_refused() {
        for (source, statement, need) in [
            (
                "document.title = intent('Hi')\n",
                "document.title = intent('Hi')",
                Need::Message,
            ),
            (
                "const label = () => intent('Hi')\nconsole.log(label())\n",
                "console.log(label())",
                reads("label"),
            ),
            // Whatever runs it.
            (
                "if (ready) {\n  start()\n}\nfunction start() { return intent('Hi') }\n",
                "if (ready) {\n  start()\n}",
                reads("start"),
            ),
            (
                "button.onclick = () => { button.title = intent('Hi') }\n",
                "button.onclick = () => { button.title = intent('Hi') }",
                Need::Message,
            ),
        ] {
            assert_eq!(
                found(source, &[]),
                [(statement.to_owned(), Refused::Statement(need))]
            );
        }
    }

    #[test]
    fn a_statement_with_a_message_and_a_name_says_the_message() {
        let source = "const label = () => intent('Hi')\nshow(label(), intent('Yo'))\n";
        assert_eq!(
            found(source, &[]),
            [(
                "show(label(), intent('Yo'))".to_owned(),
                Refused::Statement(Need::Message)
            )]
        );
    }

    #[test]
    fn a_statement_does_not_say_the_message_of_the_one_right_after_it() {
        let source = "const label = () => intent('Hi')\nshow(label());intent('Yo')\n";
        assert_eq!(
            found(source, &[]),
            [
                (
                    "show(label());".to_owned(),
                    Refused::Statement(reads("label"))
                ),
                ("intent('Yo')".to_owned(), Refused::Statement(Need::Message)),
            ]
        );
    }

    #[test]
    fn a_statement_that_reads_several_names_says_the_first() {
        let source = "const b = () => intent('B')\nconst a = () => intent('A')\nb(a(), b())\n";
        assert_eq!(
            found(source, &[]),
            [("b(a(), b())".to_owned(), Refused::Statement(reads("b")))]
        );
    }

    #[test]
    fn a_statement_that_needs_no_localizer_is_not_refused() {
        for source in [
            "console.log(1)\n",
            "const label = () => intent('Hi')\nexport { label }\n",
            "const brand = noIntent('Intlify', 'Brand')\nconsole.log(brand)\n",
        ] {
            assert_eq!(found(source, &[]), [], "{source}");
        }
    }

    /// Check that the one place refused in `source` is `part` of a
    /// declaration, which needs a Localizer as `need` says.
    fn refused_at(source: &str, part: &str, need: Need, within: bool) {
        assert_eq!(
            found(source, &[]),
            [(
                part.to_owned(),
                Refused::Declaration {
                    need,
                    within,
                    others: Vec::new()
                }
            )],
            "{source}"
        );
    }

    #[test]
    fn a_declaration_is_refused_once_with_each_part_that_runs_code() {
        for (source, parts) in [
            (
                "const a = { open: make(intent('Open')), list: [run(), ...rest], [key]: 1 }\n",
                &["make(intent('Open'))", "run()", "...rest", "[key]: 1"][..],
            ),
            // What the call is given goes with it.
            (
                "const a = make(intent('A'), run()), b = new Map()\n",
                &["make(intent('A'), run())", "new Map()"],
            ),
            (
                "const { a } = run(), b = make(intent('B'))\n",
                &["{ a } = run()", "make(intent('B'))"],
            ),
            (
                "@seal @log class A extends make() { static { run() } [key] = 1; \
                 static a = make(intent('A')); @log b = 1; static c = run(); [key]() {} \
                 d = run() }\n",
                &[
                    "@seal",
                    "@log",
                    "make()",
                    "static { run() }",
                    "[key] = 1;",
                    "make(intent('A'))",
                    "@log b = 1;",
                    "run()",
                    "[key]() {}",
                ],
            ),
        ] {
            let found = found(source, &[]);
            let [(first, Refused::Declaration { others, .. })] = &found[..] else {
                panic!("one declaration is refused in {source}: {found:?}");
            };
            let mut found = vec![first.as_str()];
            found.extend(others.iter().map(|range| &source[range.clone()]));
            assert_eq!(found, parts, "{source}");
        }
    }

    #[test]
    fn a_declaration_of_a_form_that_cannot_move_is_refused_whole() {
        for (source, whole) in [
            ("let label = mf2`Hi`\n", "let label = mf2`Hi`"),
            (
                "export var label = intent('Hi')\n",
                "var label = intent('Hi')",
            ),
            (
                "const { a } = { a: intent('Hi') }\n",
                "{ a } = { a: intent('Hi') }",
            ),
            (
                "enum Label { Hi = intent('Hi') }\n",
                "enum Label { Hi = intent('Hi') }",
            ),
            (
                "export enum Label { Hi = intent('Hi') }\n",
                "export enum Label { Hi = intent('Hi') }",
            ),
        ] {
            refused_at(source, whole, Need::Message, true);
        }
    }

    #[test]
    fn a_const_that_runs_code_with_its_message_is_refused_there() {
        for (source, part) in [
            (
                "const label = intent('Hi {$n}', { n: 1 })\n",
                "intent('Hi {$n}', { n: 1 })",
            ),
            (
                "const link = { a: intentNodes('Hi', { a }) }\n",
                "intentNodes('Hi', { a })",
            ),
            ("const text = intentNodes('Hi')\n", "intentNodes('Hi')"),
            (
                "const a = mf2`A`\nconst b = mf2`B`\nexport const label = intent(flag ? a : b)\n",
                "intent(flag ? a : b)",
            ),
            (
                "const a = mf2`A {$n}`\nconst label = intent(a, { n: 1 })\n",
                "intent(a, { n: 1 })",
            ),
            (
                "const a = mf2`A`\nconst text = intentNodes(a)\n",
                "intentNodes(a)",
            ),
            (
                "const label = { [key]: intent('Hi') }\n",
                "[key]: intent('Hi')",
            ),
            (
                "const label = () => arguments[0] + intent('Hi')\n",
                "() => arguments[0] + intent('Hi')",
            ),
            (
                "const label = () => class { static x = arguments; y = intent('Hi') }\n",
                "() => class { static x = arguments; y = intent('Hi') }",
            ),
        ] {
            refused_at(source, part, Need::Message, true);
        }
    }

    #[test]
    fn a_const_that_runs_code_with_a_name_is_refused_there() {
        for (source, part, name) in [
            (
                "const label = () => intent('Hi')\nconst shown = label()\n",
                "label()",
                "label",
            ),
            (
                "class App { title = intent('Hi') }\nconst app = new App()\n",
                "new App()",
                "App",
            ),
            // A table made from one that holds messages.
            (
                "const cats = [{ id: 1, name: intent('Hi') }]\n\
                 const byId = new Map(cats.map((cat) => [cat.id, cat]))\n",
                "new Map(cats.map((cat) => [cat.id, cat]))",
                "cats",
            ),
            // Itself, which it does not hold yet.
            (
                "const label = { all: label, text: intent('Hi') }\n",
                "label",
                "label",
            ),
        ] {
            refused_at(source, part, reads(name), true);
        }
    }

    #[test]
    fn a_const_that_runs_code_beside_its_message_is_refused_there() {
        for part in [
            "Date.now()",
            "`${x}`",
            "html`x`",
            // Declared after it, and not in the module.
            "later",
            "location",
            "Math.PI",
            "-x",
            "~1",
            "+1n",
            "() => arguments",
            "() => [function () {}, arguments]",
        ] {
            let source =
                format!("const label = {{ a: {part}, b: intent('Hi') }}\nconst later = 1\n");
            refused_at(&source, part, Need::Message, false);
        }
    }

    #[test]
    fn a_const_that_runs_code_beside_a_name_is_refused_there() {
        refused_at(
            "const greeting = mf2`Hi`\nconst label = { a: go(), b: greeting }\n",
            "go()",
            reads("greeting"),
            false,
        );
    }

    #[test]
    fn a_spread_beside_a_message_is_refused_where_it_is() {
        for (source, part) in [
            ("const label = { ...rest, b: intent('Hi') }\n", "...rest"),
            ("const labels = [intent('Hi'), ...[]]\n", "...[]"),
        ] {
            refused_at(source, part, Need::Message, false);
        }
    }

    #[test]
    fn each_declaration_that_holds_a_value_is_checked() {
        for source in [
            "const labels = [intent('Hi'), Date.now()]\n",
            "const one = 1, label = { at: Date.now(), text: intent('Hi') }\n",
            "export const label = { at: Date.now(), text: intent('Hi') }\n",
            "export default { at: Date.now(), text: intent('Hi') }\n",
            "class App { static at = Date.now(); render() { return intent('Hi') } }\n",
            "class App { static accessor at = Date.now(); render() { return intent('Hi') } }\n",
            "export class App { static at = Date.now(); render() { return intent('Hi') } }\n",
            "export default class { static at = Date.now(); render() { return intent('Hi') } }\n",
        ] {
            refused_at(source, "Date.now()", Need::Message, false);
        }
    }

    #[test]
    fn a_value_kept_as_written_may_be_no_other_than_one_written_alone() {
        for (kept, part) in [
            ("Date.now()", "Date.now()"),
            ("location", "location"),
            ("[later]", "later"),
            ("-later", "-later"),
            ("~1", "~1"),
        ] {
            let source =
                format!("const tab = {{ id: noIntent({kept}, 'why'), title: intent('Hi') }}\n");
            refused_at(&source, part, Need::Message, false);
        }
    }

    #[test]
    fn a_declaration_says_the_name_it_shares_and_no_other() {
        let refused = |need, within| Refused::Declaration {
            need,
            within,
            others: Vec::new(),
        };
        assert_eq!(
            found("var a = 0, b = 1\nvar b = intent('Hi')\n", &[]),
            [
                ("var a = 0, b = 1".to_owned(), refused(reads("b"), false)),
                (
                    "var b = intent('Hi')".to_owned(),
                    refused(Need::Message, true)
                ),
            ]
        );
    }

    #[test]
    fn a_name_whose_value_may_change_later_is_refused_where_it_is_held() {
        for change in [
            "n = 1",
            "n++",
            "n += 1",
            ";[n] = [1]",
            ";({ n } = { n: 1 })",
            "for (n of [1]) {}",
            "function next() { n = 1 }",
            "const next = () => { n = 1 }",
            "const next = { get id() { return n++ } }",
            "class Next { id = n++ }",
        ] {
            refused_at(
                &format!("let n = 0\nconst a = {{ id: n, text: intent('Hi') }}\n{change}\n"),
                "n",
                Need::Message,
                false,
            );
        }
        // A `var` may be declared again, in a block or a loop as well.
        for again in [
            "var n = 1",
            "var m = 2, n = 1",
            "var { n } = { n: 1 }",
            "if (Math.random() > 0) { var n = 1 }",
            "for (var n of [1]) {}",
        ] {
            refused_at(
                &format!("var n = 0\nconst a = {{ id: n, text: intent('Hi') }}\n{again}\n"),
                "n",
                Need::Message,
                false,
            );
        }
        // What a function or a class does may be done after it, wherever that
        // stands.
        for before in [
            "function next() { n = 1 }",
            "const next = () => n++",
            "class Next { id = n++ }",
        ] {
            refused_at(
                &format!("let n = 0\n{before}\nconst a = [n, intent('Hi')]\n"),
                "n",
                Need::Message,
                false,
            );
        }
        for source in [
            "let Base = make()\nclass App extends Base { text = intent('Hi') }\nBase = make()\n",
            "class Base {}\nclass App extends Base { text = intent('Hi') }\nBase = make()\n",
        ] {
            refused_at(source, "Base", Need::Message, false);
        }
    }

    #[test]
    fn a_name_whose_value_no_longer_changes_is_held() {
        for source in [
            "let n = 0\nconst a = { id: n, text: intent('Hi') }\nshow(n)\n",
            "let n\nn = 1\nconst a = { id: n, text: intent('Hi') }\n",
            "let n = 0\nfor (const one of [1, 2]) { n += one }\nconst a = [n, intent('Hi')]\n",
            "var n = 0\nvar n = 1\nconst a = [n, intent('Hi')]\n",
            "var n = 'a'\nconst a = [n, intent('Hi')]\ntype n = string\n",
            // Another of the same name.
            "let n = 0\nconst a = [n, intent('Hi')]\nfunction next(n) { n++ }\n",
            // What it holds may change: it is the same one.
            "const n = { a: 1 }\nconst a = [n, intent('Hi')]\nn.a = 2\n",
        ] {
            assert_eq!(found(source, &[]), [], "{source}");
        }
    }

    #[test]
    fn a_declaration_that_shares_the_name_of_one_that_moves_is_refused() {
        for (first, other) in [
            (
                "function go() { return intent('Hi') }",
                "namespace go { export const most = 3 }",
            ),
            (
                "class go { text() { return intent('Hi') } }",
                "export namespace go { export const most = 3 }",
            ),
        ] {
            refused_at(&format!("{first}\n{other}\n"), other, reads("go"), false);
        }
    }

    #[test]
    fn a_class_that_runs_code_is_refused_there() {
        for (class, part) in [
            ("@sealed class App {}", "@sealed"),
            ("class App extends HTMLElement {}", "HTMLElement"),
            ("class App extends mixin(Base) {}", "mixin(Base)"),
            ("class App { static { go() } }", "static { go() }"),
            ("class App { ['run']() {} }", "['run']() {}"),
            ("class App { @bound run() {} }", "@bound run() {}"),
            ("class App { ['x'] = 1 }", "['x'] = 1"),
            ("class App { @tracked x = 1 }", "@tracked x = 1"),
            ("class App { accessor ['x'] = 1 }", "accessor ['x'] = 1"),
            (
                "class App { @tracked accessor x = 1 }",
                "@tracked accessor x = 1",
            ),
        ] {
            let body = class.replacen('{', "{ text() { return intent('Hi') }\n", 1);
            refused_at(&format!("{body}\n"), part, Need::Message, false);
        }
    }

    #[test]
    fn a_declaration_that_runs_nothing_is_not_refused() {
        for source in [
            "function label() { return intent('Hi') }\n",
            "export default function () { return intent('Hi') }\n",
            "const label = function () { return arguments[0] + intent('Hi') }\n",
            "const label = () => function () { return arguments[0] + intent('Hi') }\n",
            // `this` is `undefined` in the factory too.
            "const label = () => this?.prefix + intent('Hi')\n",
            "const a = mf2`A`\nexport const label = intent(a)\n",
            "const label = (intent('Hi') as string)\n",
            "const label = { n: +1, m: -1, b: -1n, text: intent('Hi') }\n",
            "const label = { get now() { return Date.now() }, text: intent('Hi') }\n",
            "class Card { text() { return intent('Hi') } }\n\
             export namespace Card { export interface Props {} }\n",
            // The fields of an instance are made with it.
            "class App { at = Date.now(); text = intent('Hi') }\n",
            "class App { accessor at = Date.now(); text = intent('Hi') }\n",
            "const tab = { id: noIntent([1, 'a'], 'why'), title: intent('Hi') }\n",
            "import { Base } from './base'\nclass App extends Base { text = intent('Hi') }\n",
            "class Base {}\nclass App extends Base { static n = 1; text = intent('Hi') }\n",
            // A name is there from the first statement that declares it on.
            "function go() {}\nconst a = [go, intent('Hi')]\nnamespace go { export const b = 1 }\n",
        ] {
            assert_eq!(found(source, &[]), [], "{source}");
        }
    }

    #[test]
    fn an_import_with_attributes_of_a_name_that_needs_a_localizer_is_refused() {
        let with = |names: &str| {
            let import = format!("import {names} from './inbox' with {{ type: 'js' }}");
            let found = found(
                &format!("{import}\n"),
                &[("./inbox", &["label", "default"])],
            );
            let whole = [(import, Refused::Attributes)];
            assert!(found.is_empty() || found == whole, "{found:?}");
            !found.is_empty()
        };
        assert!(with("{ label }"));
        assert!(with("{ LIMIT, label as text }"));
        assert!(with("open"));
        assert!(!with("{ LIMIT }"));
        assert!(!with("{ type label }"));
        assert!(!with("* as inbox"));
    }

    #[test]
    fn an_export_by_the_name_of_the_factory_is_refused() {
        let label = "const label = () => intent('Hi')\n";
        for (source, part) in [
            (
                "export function createApplication() {}\n",
                "export function createApplication() {}",
            ),
            (
                "export { other as createApplication } from './other'\n",
                "other as createApplication",
            ),
            (
                "const one = 1\nexport { one, one as createApplication }\n",
                "one as createApplication",
            ),
            (
                "export * as createApplication from './other'\n",
                "export * as createApplication from './other'",
            ),
        ] {
            assert_eq!(
                found(&format!("{source}{label}"), &[]),
                [(part.to_owned(), Refused::Factory)]
            );
        }
    }

    #[test]
    fn a_module_that_passes_on_what_needs_a_localizer_has_a_factory() {
        let own = "export function createApplication() {}";
        for passed in [
            "import { label } from './inbox'\nexport { label }\n",
            "export { label } from './inbox'\n",
            "export * from './inbox'\n",
        ] {
            assert_eq!(
                found(&format!("{passed}{own}\n"), &[("./inbox", &["label"])]),
                [(own.to_owned(), Refused::Factory)],
                "{passed}"
            );
        }
    }

    #[test]
    fn a_module_without_a_factory_may_export_by_its_name() {
        for source in [
            "",
            "import { intent } from 'intlify'\n",
            "const brand = noIntent('Acme', 'A brand name')\n",
            // None of these gives the module a name that needs one, or passes
            // such a name on.
            "import { label } from './inbox'\n",
            "import { LIMIT } from './inbox'\nexport { LIMIT }\n",
            "export { LIMIT } from './inbox'\n",
            "export * as inbox from './inbox'\n",
            "export * from './inbox'\nexport const label = 1\n",
        ] {
            let source = format!("{source}export function createApplication() {{}}\n");
            assert_eq!(found(&source, &[("./inbox", &["label"])]), [], "{source}");
        }
    }

    #[test]
    fn a_name_of_the_factory_that_is_not_exported_is_not_refused() {
        let label = "const label = () => intent('Hi')\n";
        for source in [
            "function createApplication() {}\n",
            "export { createApplication as start } from './other'\n",
            "export type createApplication = string\n",
            "export type { createApplication } from './other'\n",
            "export { type createApplication } from './other'\n",
            "export type * as createApplication from './other'\n",
        ] {
            let source = format!("{source}{label}");
            assert_eq!(found(&source, &[]), [], "{source}");
        }
    }

    /// What is refused in a function that runs `statement`, beside the
    /// namespace `inbox` of a unit whose `label`, default export, and
    /// `the label` need a Localizer.
    fn with_namespace(statement: &str) -> Vec<(String, Refused)> {
        found(
            &format!(
                "import * as inbox from './inbox'\nexport async function show(name: string, other: any) {{\n  {statement}\n}}\n"
            ),
            &[("./inbox", &["label", "default", "the label"])],
        )
    }

    /// Check that `part` of `statement` is refused, which `import` is to be
    /// written for, where one is.
    fn taken_at(statement: &str, part: &str, import: Option<&str>) {
        assert_eq!(
            with_namespace(statement),
            [(
                part.to_owned(),
                Refused::Namespace(import.map(str::to_owned))
            )],
            "{statement}"
        );
    }

    const LABEL: Option<&str> = Some("import { label } from './inbox'");

    #[test]
    fn a_name_that_needs_a_localizer_read_from_a_namespace_is_refused() {
        taken_at("return inbox.label()", "inbox.label", LABEL);
        taken_at("other(inbox.label)", "inbox.label", LABEL);
        taken_at("inbox['label']()", "inbox['label']", LABEL);
        taken_at("inbox[`label`]()", "inbox[`label`]", LABEL);
        taken_at("inbox?.label()", "inbox?.label", LABEL);
    }

    #[test]
    fn a_name_that_needs_a_localizer_is_refused_through_what_gives_the_namespace_on() {
        for object in [
            "inbox!",
            "(inbox)",
            "(inbox as any)",
            "(<any>inbox)",
            "(inbox satisfies object)",
            "(inbox ?? other)",
            "(name ? inbox : other)",
            "(0, inbox)",
            "(other && inbox)",
            "(inbox || other)",
            "(await inbox)",
        ] {
            let read = format!("{object}.label");
            taken_at(&format!("{read}()"), &read, LABEL);
        }
        taken_at(
            "other((other = inbox).label)",
            "(other = inbox).label",
            LABEL,
        );
    }

    #[test]
    fn a_name_that_needs_a_localizer_taken_out_of_a_namespace_is_refused() {
        for (statement, part) in [
            ("const { label } = inbox", "label"),
            ("const { LIMIT, label: text } = inbox", "label: text"),
            ("const { 'label': text } = inbox", "'label': text"),
            ("const { label } = inbox as any", "label"),
            ("const { label } = await inbox", "label"),
            ("for (const { label } = inbox; ;) {}", "label"),
            ("let label; ({ label } = inbox)", "label"),
            ("({ LIMIT: other, label: other } = inbox!)", "label: other"),
            ("({ 'label': other } = inbox)", "'label': other"),
            (
                "function open({ label } = inbox) { return label() }",
                "label",
            ),
            ("other(({ label } = inbox) => label())", "label"),
            ("const { page: { label } = inbox } = other", "label"),
            ("const [{ label } = inbox] = other", "label"),
            (
                "({ page: { label: other } = inbox } = other)",
                "label: other",
            ),
        ] {
            taken_at(statement, part, LABEL);
        }
        taken_at(
            "other(({ LIMIT: other } = inbox).label)",
            "({ LIMIT: other } = inbox).label",
            LABEL,
        );
    }

    #[test]
    fn each_name_taken_out_of_a_namespace_is_refused() {
        let named = |import: &str| Refused::Namespace(Some(import.to_owned()));
        assert_eq!(
            with_namespace("const { label, default: open } = inbox"),
            [
                ("label".to_owned(), named("import { label } from './inbox'")),
                (
                    "default: open".to_owned(),
                    named("import name from './inbox'")
                ),
            ]
        );
    }

    #[test]
    fn what_a_namespace_is_only_asked_before_is_not_taken_out_of_it() {
        for statement in [
            "(inbox && other).label()",
            "(inbox ? other : name).label()",
            "(inbox, other).label()",
            "const { label } = inbox && other",
            "const all = { ...(inbox && other) }",
            "for (const name in other) other(inbox)",
        ] {
            assert_eq!(with_namespace(statement), [], "{statement}");
        }
    }

    #[test]
    fn a_name_a_namespace_is_asked_for_is_refused() {
        for asked in [
            "'label' in inbox",
            "`label` in (inbox as any)",
            "('label' as string) in inbox",
        ] {
            taken_at(&format!("return {asked}"), asked, LABEL);
        }
        for asked in ["name in inbox", "`${name}` in inbox"] {
            taken_at(&format!("return {asked}"), asked, None);
        }
        for statement in [
            "return 'LIMIT' in inbox",
            "return inbox in other",
            "return other === inbox",
            "return other instanceof inbox",
        ] {
            assert_eq!(with_namespace(statement), [], "{statement}");
        }
    }

    #[test]
    fn a_name_the_code_makes_is_refused_of_a_namespace() {
        taken_at("inbox[name]()", "inbox[name]", None);
        taken_at("const { [name]: text } = inbox", "[name]: text", None);
        taken_at("({ [name]: other } = inbox)", "[name]: other", None);
    }

    #[test]
    fn the_names_of_a_namespace_are_not_taken_together() {
        for (statement, part) in [
            ("for (const key in inbox) other(key)", "inbox"),
            ("for (other in inbox) other()", "inbox"),
            ("const { LIMIT, ...rest } = inbox", "...rest"),
            ("({ LIMIT: other, ...other } = inbox)", "...other"),
            ("const settings = { ...inbox }", "...inbox"),
            (
                "const settings = { ...(inbox as any) }",
                "...(inbox as any)",
            ),
        ] {
            taken_at(statement, part, None);
        }
    }

    #[test]
    fn a_name_no_import_can_bind_is_imported_as_another() {
        let default = Some("import name from './inbox'");
        taken_at("inbox.default()", "inbox.default", default);
        taken_at("const { default: open } = inbox", "default: open", default);
        taken_at(
            "inbox['the label']()",
            "inbox['the label']",
            Some("import { \"the label\" as name } from './inbox'"),
        );
    }

    #[test]
    fn a_name_an_alias_takes_out_of_a_namespace_is_refused() {
        let aliased = |alias: &str| {
            found(
                &format!("import * as inbox from './inbox'\n{alias}\nexport const LIMIT = 1\n"),
                &[("./inbox", &["label"])],
            )
        };
        let refused = aliased("import label = inbox.label");
        assert!(refused.contains(&(
            "inbox.label".to_owned(),
            Refused::Namespace(LABEL.map(str::to_owned))
        )));
        for alias in [
            "import limit = inbox.LIMIT",
            "type Label = typeof inbox.label",
            "type Label = inbox.label",
        ] {
            assert_eq!(aliased(alias), [], "{alias}");
        }
    }

    #[test]
    fn a_namespace_is_given_whole_and_a_name_that_needs_none_is_taken_out_of_it() {
        for statement in [
            "other(inbox)",
            "const pages = { inbox, others: [inbox] }",
            "const whole = inbox",
            "other[inbox]",
            "return inbox['LIMIT']",
            "const { LIMIT } = inbox",
            "const { LIMIT: limit = 3 } = inbox",
            "({ LIMIT: other } = inbox)",
            "const [first] = other[inbox.LIMIT]",
            "return (inbox as any).LIMIT",
        ] {
            assert_eq!(with_namespace(statement), [], "{statement}");
        }
    }

    #[test]
    fn what_reads_a_name_from_a_namespace_needs_a_localizer_too() {
        // So that a reader is told of the call beside the read it comes from.
        let source = "import * as inbox from './inbox'\n\
                      function open(name: string) { inbox[name]() }\n\
                      function start() { inbox.label() }\n\
                      start()\n\
                      open('label')\n\
                      inbox.label()\n";
        let needed = [("./inbox", ["label"].as_slice())];
        let label = Refused::Namespace(LABEL.map(str::to_owned));
        assert_eq!(
            found(source, &needed),
            [
                ("inbox[name]".to_owned(), Refused::Namespace(None)),
                ("inbox.label".to_owned(), label.clone()),
                ("start()".to_owned(), Refused::Statement(reads("start"))),
                (
                    "open('label')".to_owned(),
                    Refused::Statement(reads("open"))
                ),
                (
                    "inbox.label()".to_owned(),
                    Refused::Statement(reads("inbox.label"))
                ),
                ("inbox.label".to_owned(), label),
            ]
        );
    }

    #[test]
    fn a_statement_that_takes_every_name_of_a_namespace_reads_the_namespace() {
        let source = "import * as inbox from './inbox'\nshow({ ...inbox })\n";
        assert_eq!(
            found(source, &[("./inbox", &["label"])]),
            [
                (
                    "show({ ...inbox })".to_owned(),
                    Refused::Statement(reads("inbox"))
                ),
                ("...inbox".to_owned(), Refused::Namespace(None)),
            ]
        );
    }

    #[test]
    fn every_place_is_found_in_the_order_of_the_source() {
        let source = "import { title } from './inbox' with { type: 'js' }\n\
                      export { title as createApplication }\n\
                      let label = intent('Hi')\n\
                      const at = { text: title, now: Date.now(), then: Date.now() }\n\
                      document.title = title()\n\
                      show(label)\n";
        let found = found(source, &[("./inbox", &["title"])]);
        let texts: Vec<&str> = found.iter().map(|(text, _)| text.as_str()).collect();
        assert_eq!(
            texts,
            [
                "import { title } from './inbox' with { type: 'js' }",
                "title as createApplication",
                "let label = intent('Hi')",
                // One for each declaration.
                "Date.now()",
                "document.title = title()",
                "show(label)",
            ]
        );
    }
}
