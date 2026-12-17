// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! Which values at a sink are traced to explicit authoring.
//!
//! A value an `intent()` or `noIntent()` call gives was localized, or
//! excluded, where it was authored, so a sink takes it as it is. A value is
//! traced only through these forms: such a call; a read of a `const`
//! initialized with a traced value; a read, by a static property name, of a
//! `const` holding an object literal every property of which is a traced
//! value or another such object literal, a table; a direct call, by name,
//! of a function, a declaration or a `const` function expression or arrow
//! function, neither async nor a generator, every `return` of which gives a
//! traced value; and a conditional expression both branches of which are
//! traced. A name another unit exports is traced as the build says. What
//! each name holds is decided by repeating over the unit until nothing
//! changes, so the order of the declarations does not matter. Anything else,
//! a parameter, a `let` or `var`, a method call, a computed property, an
//! array element, is not followed.
//!
//! Code that writes a property of a table, by assignment, `delete`, or an
//! update, could put any text there, so it is found and reported.

use std::collections::BTreeMap;

use oxc_ast::ast::{
    ArrowFunctionExpression, AssignmentExpression, AssignmentTarget, AssignmentTargetMaybeDefault,
    AssignmentTargetProperty, BindingPattern, ChainElement, Class, Expression, ForInStatement,
    ForOfStatement, Function, FunctionBody, IdentifierReference, ObjectPropertyKind, Program,
    PropertyKind, ReturnStatement, SimpleAssignmentTarget, Statement, UnaryExpression,
    UnaryOperator, UpdateExpression, VariableDeclaration, VariableDeclarationKind,
};
use oxc_ast_visit::{walk, Visit};
use oxc_semantic::{ScopeFlags, Scoping, SymbolId};
use oxc_span::Span;

use crate::binding::{Intrinsic, IntrinsicSymbols};
use crate::syntax::transparent;

/// What a name holds, as far as a value at a sink is traced through it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Traced {
    /// A value an `intent()` or `noIntent()` call gave.
    Value,
    /// A function every `return` of which gives such a value.
    Function,
    /// An object literal of such values and further such objects, by
    /// property name.
    Table(BTreeMap<String, Traced>),
}

/// What each binding of a unit holds, for the ones that hold something
/// traced.
#[derive(Debug, Default)]
pub(crate) struct Traces {
    by_symbol: BTreeMap<SymbolId, Traced>,
}

impl Traces {
    /// Decide what each binding of `program` holds, given what the names it
    /// imports hold, `imported`.
    pub(crate) fn of(
        program: &Program<'_>,
        scoping: &Scoping,
        intrinsics: &IntrinsicSymbols,
        imported: &BTreeMap<SymbolId, Traced>,
    ) -> Self {
        let mut traces = Self {
            by_symbol: imported.clone(),
        };
        // Each round decides what it can from what the rounds before it
        // decided, and a binding is decided once, so the rounds end by the
        // number of bindings.
        loop {
            let mut round = Round {
                reader: Reader {
                    scoping,
                    intrinsics,
                },
                traces: &traces,
                decided: Vec::new(),
            };
            round.visit_program(program);
            if round.decided.is_empty() {
                return traces;
            }
            traces.by_symbol.extend(round.decided);
        }
    }

    /// Whether `expression` gives a value traced to explicit authoring.
    pub(crate) fn traced(
        &self,
        expression: &Expression<'_>,
        scoping: &Scoping,
        intrinsics: &IntrinsicSymbols,
    ) -> bool {
        Reader {
            scoping,
            intrinsics,
        }
        .held(expression, self)
            == Some(Traced::Value)
    }

    /// What the binding `symbol` holds, if anything traced.
    pub(crate) fn get(&self, symbol: SymbolId) -> Option<&Traced> {
        self.by_symbol.get(&symbol)
    }

    /// Each member of a table that `program` writes, in source order.
    pub(crate) fn table_writes(&self, program: &Program<'_>, scoping: &Scoping) -> Vec<Span> {
        let mut writes = Writes {
            scoping,
            traces: self,
            found: Vec::new(),
        };
        writes.visit_program(program);
        writes.found
    }
}

/// Reads expressions against what the bindings hold.
struct Reader<'r> {
    scoping: &'r Scoping,
    intrinsics: &'r IntrinsicSymbols,
}

impl Reader<'_> {
    fn symbol(&self, identifier: &IdentifierReference<'_>) -> Option<SymbolId> {
        let reference = self.scoping.get_reference(identifier.reference_id.get()?);
        if !reference.is_value() {
            return None;
        }
        reference.symbol_id()
    }

    /// What `expression` gives, if it is traced.
    fn held(&self, expression: &Expression<'_>, traces: &Traces) -> Option<Traced> {
        match transparent(expression) {
            Expression::CallExpression(call) if !call.optional => {
                let Expression::Identifier(callee) = transparent(&call.callee) else {
                    return None;
                };
                let symbol = self.symbol(callee)?;
                match self.intrinsics.get(symbol) {
                    Some(Intrinsic::Intent | Intrinsic::NoIntent) => Some(Traced::Value),
                    Some(_) => None,
                    None => {
                        (traces.get(symbol) == Some(&Traced::Function)).then_some(Traced::Value)
                    }
                }
            }
            Expression::Identifier(identifier) => match traces.get(self.symbol(identifier)?)? {
                Traced::Function => None,
                held => Some(held.clone()),
            },
            Expression::StaticMemberExpression(member) if !member.optional => {
                match self.held(&member.object, traces)? {
                    Traced::Table(properties) => {
                        properties.get(member.property.name.as_str()).cloned()
                    }
                    _ => None,
                }
            }
            Expression::ConditionalExpression(conditional) => {
                (self.held(&conditional.consequent, traces) == Some(Traced::Value)
                    && self.held(&conditional.alternate, traces) == Some(Traced::Value))
                .then_some(Traced::Value)
            }
            Expression::ObjectExpression(object) => {
                let mut properties = BTreeMap::new();
                for property in &object.properties {
                    let ObjectPropertyKind::ObjectProperty(property) = property else {
                        return None;
                    };
                    if property.computed || property.method || property.kind != PropertyKind::Init {
                        return None;
                    }
                    let name = property.key.static_name()?;
                    match self.held(&property.value, traces)? {
                        Traced::Function => return None,
                        held => {
                            properties.insert(name.into_owned(), held);
                        }
                    }
                }
                Some(Traced::Table(properties))
            }
            _ => None,
        }
    }
}

/// One walk of a unit that decides, for each `const` and function
/// declaration not decided yet, what it holds as far as the rounds before
/// it decided.
struct Round<'r> {
    reader: Reader<'r>,
    traces: &'r Traces,
    decided: Vec<(SymbolId, Traced)>,
}

impl Round<'_> {
    fn undecided(&self, symbol: Option<SymbolId>) -> Option<SymbolId> {
        symbol.filter(|symbol| self.traces.get(*symbol).is_none())
    }

    /// Whether a function returns, and every `return` of its body gives a
    /// traced value.
    fn returns_traced(&self, function: &Function<'_>) -> bool {
        !function.r#async
            && !function.generator
            && function
                .body
                .as_ref()
                .is_some_and(|body| self.body_returns_traced(body))
    }

    fn body_returns_traced(&self, body: &FunctionBody<'_>) -> bool {
        let mut check = ReturnCheck {
            reader: &self.reader,
            traces: self.traces,
            returns: false,
            traced: true,
        };
        for statement in &body.statements {
            check.visit_statement(statement);
        }
        check.returns && check.traced
    }

    fn arrow_returns_traced(&self, arrow: &ArrowFunctionExpression<'_>) -> bool {
        if arrow.r#async {
            return false;
        }
        if arrow.expression {
            return match arrow.body.statements.first() {
                Some(Statement::ExpressionStatement(statement)) => {
                    self.reader.held(&statement.expression, self.traces) == Some(Traced::Value)
                }
                _ => false,
            };
        }
        self.body_returns_traced(&arrow.body)
    }
}

impl<'a> Visit<'a> for Round<'_> {
    fn visit_variable_declaration(&mut self, declaration: &VariableDeclaration<'a>) {
        if declaration.kind == VariableDeclarationKind::Const {
            for declarator in &declaration.declarations {
                let (BindingPattern::BindingIdentifier(binding), Some(init)) =
                    (&declarator.id, &declarator.init)
                else {
                    continue;
                };
                let Some(symbol) = self.undecided(binding.symbol_id.get()) else {
                    continue;
                };
                let held = match transparent(init) {
                    Expression::FunctionExpression(function) => {
                        self.returns_traced(function).then_some(Traced::Function)
                    }
                    Expression::ArrowFunctionExpression(arrow) => {
                        self.arrow_returns_traced(arrow).then_some(Traced::Function)
                    }
                    value => self.reader.held(value, self.traces),
                };
                if let Some(held) = held {
                    self.decided.push((symbol, held));
                }
            }
        }
        walk::walk_variable_declaration(self, declaration);
    }

    fn visit_function(&mut self, function: &Function<'a>, flags: ScopeFlags) {
        if function.is_declaration() {
            let symbol = function.id.as_ref().and_then(|id| id.symbol_id.get());
            if let Some(symbol) = self.undecided(symbol) {
                if self.returns_traced(function) {
                    self.decided.push((symbol, Traced::Function));
                }
            }
        }
        walk::walk_function(self, function, flags);
    }
}

/// Checks the `return` statements of one body, not of the functions inside
/// it: whether there is one, and whether each gives a traced value.
struct ReturnCheck<'c, 'r> {
    reader: &'c Reader<'r>,
    traces: &'c Traces,
    returns: bool,
    traced: bool,
}

impl<'a> Visit<'a> for ReturnCheck<'_, '_> {
    fn visit_return_statement(&mut self, statement: &ReturnStatement<'a>) {
        self.returns = true;
        self.traced &= statement
            .argument
            .as_ref()
            .is_some_and(|value| self.reader.held(value, self.traces) == Some(Traced::Value));
    }

    fn visit_function(&mut self, _function: &Function<'a>, _flags: ScopeFlags) {}

    fn visit_arrow_function_expression(&mut self, _arrow: &ArrowFunctionExpression<'a>) {}

    fn visit_class(&mut self, _class: &Class<'a>) {}
}

/// Finds the members of tables that a unit writes.
struct Writes<'w> {
    scoping: &'w Scoping,
    traces: &'w Traces,
    found: Vec<Span>,
}

impl Writes<'_> {
    /// Whether `object`, through member reads, is a table's binding.
    fn of_table(&self, object: &Expression<'_>) -> bool {
        match transparent(object) {
            Expression::Identifier(identifier) => identifier
                .reference_id
                .get()
                .and_then(|reference| self.scoping.get_reference(reference).symbol_id())
                .and_then(|symbol| self.traces.get(symbol))
                .is_some_and(|held| matches!(held, Traced::Table(_))),
            Expression::StaticMemberExpression(member) => self.of_table(&member.object),
            Expression::ComputedMemberExpression(member) => self.of_table(&member.object),
            _ => false,
        }
    }

    fn simple(&mut self, target: &SimpleAssignmentTarget<'_>) {
        let (object, span) = match target {
            SimpleAssignmentTarget::StaticMemberExpression(member) => (&member.object, member.span),
            SimpleAssignmentTarget::ComputedMemberExpression(member) => {
                (&member.object, member.span)
            }
            SimpleAssignmentTarget::PrivateFieldExpression(member) => (&member.object, member.span),
            _ => return,
        };
        if self.of_table(object) {
            self.found.push(span);
        }
    }

    fn target(&mut self, target: &AssignmentTarget<'_>) {
        match target {
            AssignmentTarget::ArrayAssignmentTarget(array) => {
                for element in array.elements.iter().flatten() {
                    self.maybe_default(element);
                }
                if let Some(rest) = &array.rest {
                    self.target(&rest.target);
                }
            }
            AssignmentTarget::ObjectAssignmentTarget(object) => {
                for property in &object.properties {
                    match property {
                        AssignmentTargetProperty::AssignmentTargetPropertyIdentifier(_) => {}
                        AssignmentTargetProperty::AssignmentTargetPropertyProperty(property) => {
                            self.maybe_default(&property.binding);
                        }
                    }
                }
                if let Some(rest) = &object.rest {
                    self.target(&rest.target);
                }
            }
            other => {
                if let Some(simple) = other.as_simple_assignment_target() {
                    self.simple(simple);
                }
            }
        }
    }

    fn maybe_default(&mut self, target: &AssignmentTargetMaybeDefault<'_>) {
        match target {
            AssignmentTargetMaybeDefault::AssignmentTargetWithDefault(with) => {
                self.target(&with.binding);
            }
            other => {
                if let Some(target) = other.as_assignment_target() {
                    self.target(target);
                }
            }
        }
    }

    fn deleted(&mut self, expression: &Expression<'_>) {
        let (object, span) = match transparent(expression) {
            Expression::StaticMemberExpression(member) => (&member.object, member.span),
            Expression::ComputedMemberExpression(member) => (&member.object, member.span),
            Expression::ChainExpression(chain) => match &chain.expression {
                ChainElement::StaticMemberExpression(member) => (&member.object, member.span),
                ChainElement::ComputedMemberExpression(member) => (&member.object, member.span),
                _ => return,
            },
            _ => return,
        };
        if self.of_table(object) {
            self.found.push(span);
        }
    }
}

impl<'a> Visit<'a> for Writes<'_> {
    fn visit_assignment_expression(&mut self, assignment: &AssignmentExpression<'a>) {
        self.target(&assignment.left);
        walk::walk_assignment_expression(self, assignment);
    }

    fn visit_update_expression(&mut self, update: &UpdateExpression<'a>) {
        self.simple(&update.argument);
        walk::walk_update_expression(self, update);
    }

    fn visit_unary_expression(&mut self, unary: &UnaryExpression<'a>) {
        if unary.operator == UnaryOperator::Delete {
            self.deleted(&unary.argument);
        }
        walk::walk_unary_expression(self, unary);
    }

    fn visit_for_in_statement(&mut self, statement: &ForInStatement<'a>) {
        if let Some(target) = statement.left.as_assignment_target() {
            self.target(target);
        }
        walk::walk_for_in_statement(self, statement);
    }

    fn visit_for_of_statement(&mut self, statement: &ForOfStatement<'a>) {
        if let Some(target) = statement.left.as_assignment_target() {
            self.target(target);
        }
        walk::walk_for_of_statement(self, statement);
    }
}
