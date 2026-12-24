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

use std::collections::{BTreeMap, BTreeSet};

use oxc_ast::ast::{
    Argument, ArrowFunctionExpression, AssignmentExpression, AssignmentOperator, AssignmentTarget,
    AssignmentTargetMaybeDefault, AssignmentTargetProperty, BindingPattern, CallExpression,
    ChainElement, Class, Expression, ForInStatement, ForOfStatement, Function, FunctionBody,
    IdentifierReference, ObjectPropertyKind, Program, PropertyKind, ReturnStatement,
    SimpleAssignmentTarget, Statement, UnaryExpression, UnaryOperator, UpdateExpression,
    VariableDeclaration, VariableDeclarationKind,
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

    /// Each member of a table that `program` writes, in source order, with
    /// what the names it imports from `intrinsics` are.
    pub(crate) fn table_writes(
        &self,
        program: &Program<'_>,
        scoping: &Scoping,
        intrinsics: &IntrinsicSymbols,
    ) -> Vec<Span> {
        let mut writes = Writes {
            reader: Reader {
                scoping,
                intrinsics,
            },
            traces: self,
            found: Vec::new(),
            given_text: BTreeSet::new(),
        };
        writes.visit_program(program);
        let Writes {
            found, given_text, ..
        } = writes;
        found
            .into_iter()
            .filter(|(_, table, holds)| *holds || given_text.contains(table))
            .map(|(span, ..)| span)
            .collect()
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
///
/// A table that holds no text is as good as an object of anything else: no
/// text is read out of it. So is a write to it, until the unit puts in it
/// something that holds text, which a write through it may then change.
struct Writes<'w> {
    reader: Reader<'w>,
    traces: &'w Traces,
    /// Each member written: where, the binding of the table it is read
    /// from, and whether the table written holds text.
    found: Vec<(Span, SymbolId, bool)>,
    /// The bindings of the tables the unit puts something that holds text
    /// in.
    given_text: BTreeSet<SymbolId>,
}

impl<'w> Writes<'w> {
    /// The binding of the table that `object`, through member reads, is
    /// read from, and the table it is as far as that binding tells: the
    /// table held at a member, or else the one the member is read from.
    fn table(&self, object: &Expression<'_>) -> Option<(SymbolId, &'w Traced)> {
        match transparent(object) {
            Expression::Identifier(identifier) => {
                let symbol = self.reader.symbol(identifier)?;
                let held = self.traces.get(symbol)?;
                matches!(held, Traced::Table(_)).then_some((symbol, held))
            }
            Expression::StaticMemberExpression(member) => {
                let (symbol, held) = self.table(&member.object)?;
                let inner = match held {
                    Traced::Table(entries) => entries.get(member.property.name.as_str()),
                    _ => None,
                };
                Some((symbol, inner.unwrap_or(held)))
            }
            Expression::ComputedMemberExpression(member) => self.table(&member.object),
            _ => None,
        }
    }

    /// Note the write of the member at `span` of `object`.
    fn wrote(&mut self, object: &Expression<'_>, span: Span) {
        if let Some((table, held)) = self.table(object) {
            self.found.push((span, table, holds_text(held)));
        }
    }

    /// Note that the table `object` is read from is given `value`.
    fn given(&mut self, object: &Expression<'_>, value: &Expression<'_>) {
        if let Some((table, _)) = self.table(object) {
            if self
                .reader
                .held(value, self.traces)
                .is_some_and(|held| holds_text(&held))
            {
                self.given_text.insert(table);
            }
        }
    }

    /// Whether `callee` is the global `Object.assign()`.
    fn is_object_assign(&self, callee: &Expression<'_>) -> bool {
        let Expression::StaticMemberExpression(member) = transparent(callee) else {
            return false;
        };
        let Expression::Identifier(object) = transparent(&member.object) else {
            return false;
        };
        member.property.name == "assign"
            && object.name == "Object"
            && object.reference_id.get().is_some_and(|reference| {
                self.reader
                    .scoping
                    .get_reference(reference)
                    .symbol_id()
                    .is_none()
            })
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
        self.wrote(object, span);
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
        self.wrote(object, span);
    }
}

/// Whether `held` holds text: it is a traced value, or a table that holds
/// one.
fn holds_text(held: &Traced) -> bool {
    match held {
        Traced::Table(entries) => entries.values().any(holds_text),
        _ => true,
    }
}

impl<'a> Visit<'a> for Writes<'_> {
    fn visit_assignment_expression(&mut self, assignment: &AssignmentExpression<'a>) {
        self.target(&assignment.left);
        if assignment.operator == AssignmentOperator::Assign {
            let object = match &assignment.left {
                AssignmentTarget::StaticMemberExpression(member) => Some(&member.object),
                AssignmentTarget::ComputedMemberExpression(member) => Some(&member.object),
                _ => None,
            };
            if let Some(object) = object {
                self.given(object, &assignment.right);
            }
        }
        walk::walk_assignment_expression(self, assignment);
    }

    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        if self.is_object_assign(&call.callee) {
            let mut arguments = call.arguments.iter().filter_map(Argument::as_expression);
            if let Some(target) = arguments.next() {
                for source in arguments {
                    self.given(target, source);
                }
            }
        }
        walk::walk_call_expression(self, call);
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

#[cfg(test)]
mod tests {
    use oxc_allocator::Allocator;

    use super::*;
    use crate::binding;
    use crate::grammar::Grammar;
    use crate::test_support::{bindings, parse, reporter, PRELUDE};

    /// Whether the value the last statement of `text`, after the intrinsics'
    /// import, assigns to `sink` is traced.
    fn traced(text: &str) -> bool {
        let text = format!("{PRELUDE}{text}");
        let allocator = Allocator::default();
        let parsed = parse(&allocator, &text, Grammar::JsModule);
        let mut reporter = reporter(&text);
        let intrinsics = binding::scan(parsed.program, &bindings(), &mut reporter).unwrap();
        let scoping = parsed.semantic.scoping();
        let traces = Traces::of(parsed.program, scoping, &intrinsics, &BTreeMap::new());
        let Some(Statement::ExpressionStatement(last)) = parsed.program.body.last() else {
            panic!("the text ends with `sink = value`");
        };
        let Expression::AssignmentExpression(assignment) = &last.expression else {
            panic!("the text ends with `sink = value`");
        };
        traces.traced(&assignment.right, scoping, &intrinsics)
    }

    /// The text of each member of a table that `text`, after the
    /// intrinsics' import, writes.
    fn written(text: &str) -> Vec<String> {
        let text = format!("{PRELUDE}{text}");
        let allocator = Allocator::default();
        let parsed = parse(&allocator, &text, Grammar::JsModule);
        let mut reporter = reporter(&text);
        let intrinsics = binding::scan(parsed.program, &bindings(), &mut reporter).unwrap();
        let scoping = parsed.semantic.scoping();
        let traces = Traces::of(parsed.program, scoping, &intrinsics, &BTreeMap::new());
        traces
            .table_writes(parsed.program, scoping, &intrinsics)
            .into_iter()
            .map(|span| text[span.start as usize..span.end as usize].to_owned())
            .collect()
    }

    /// What the first binding named `name` in `text`, after the intrinsics'
    /// import, holds.
    fn held_by(text: &str, name: &str) -> Option<Traced> {
        let text = format!("{PRELUDE}{text}");
        let allocator = Allocator::default();
        let parsed = parse(&allocator, &text, Grammar::JsModule);
        let mut reporter = reporter(&text);
        let intrinsics = binding::scan(parsed.program, &bindings(), &mut reporter).unwrap();
        let scoping = parsed.semantic.scoping();
        let traces = Traces::of(parsed.program, scoping, &intrinsics, &BTreeMap::new());
        let symbol = scoping
            .symbol_ids()
            .find(|symbol| scoping.symbol_name(*symbol) == name)
            .expect("the name is bound");
        traces.get(symbol).cloned()
    }

    const TABLE: &str = "const t = { save: intent('Save'), form: { title: intent('Title') } }\n";

    #[test]
    fn a_call_of_intent_or_no_intent_is_traced() {
        assert!(traced("sink = intent('Save')\n"));
        assert!(traced("sink = noIntent(name, 'Server text')\n"));
    }

    #[test]
    fn a_call_of_another_intrinsic_is_not_traced() {
        assert!(!traced("sink = mf2('Save')\n"));
    }

    #[test]
    fn an_optional_call_is_not_followed() {
        assert!(!traced(
            "const label = () => intent('Save')\nsink = label?.()\n"
        ));
    }

    #[test]
    fn a_call_through_parentheses_is_followed() {
        assert!(traced(
            "const label = () => intent('Save')\nsink = (label)()\n"
        ));
    }

    #[test]
    fn a_call_of_a_value_or_a_table_is_not_traced() {
        assert!(!traced("const save = intent('Save')\nsink = save()\n"));
        assert!(!traced(&format!("{TABLE}sink = t()\n")));
    }

    #[test]
    fn a_const_that_holds_a_function_is_not_followed() {
        assert!(!traced(
            "function label() { return intent('Save') }\nconst alias = label\nsink = alias()\n"
        ));
    }

    #[test]
    fn a_table_member_read_by_its_name_is_traced() {
        assert!(traced(&format!("{TABLE}sink = t.form.title\n")));
    }

    #[test]
    fn an_optional_member_is_not_followed() {
        assert!(!traced(&format!("{TABLE}sink = t?.save\n")));
    }

    #[test]
    fn a_member_a_table_lacks_is_not_traced() {
        assert!(!traced(&format!("{TABLE}sink = t.cancel\n")));
    }

    #[test]
    fn a_member_of_a_value_is_not_traced() {
        assert!(!traced("const save = intent('Save')\nsink = save.length\n"));
    }

    #[test]
    fn a_table_itself_is_no_value() {
        assert!(!traced(&format!("{TABLE}sink = t.form\n")));
    }

    #[test]
    fn a_conditional_is_traced_only_when_both_branches_are() {
        assert!(traced(
            "const save = intent('Save')\nsink = flag ? save : intent('Cancel')\n"
        ));
        assert!(!traced(
            "const save = intent('Save')\nsink = flag ? save : other\n"
        ));
        assert!(!traced(
            "const save = intent('Save')\nsink = flag ? other : save\n"
        ));
    }

    #[test]
    fn an_object_with_a_spread_or_a_computed_name_is_no_table() {
        assert!(!traced(
            "const t = { ...rest, save: intent('Save') }\nsink = t.save\n"
        ));
        assert!(!traced(
            "const t = { ['save']: intent('Save') }\nsink = t.save\n"
        ));
    }

    #[test]
    fn an_object_with_a_function_member_is_no_table() {
        assert!(!traced(
            "function label() { return intent('Save') }\nconst t = { save: intent('Save'), label }\nsink = t.save\n"
        ));
    }

    #[test]
    fn a_generator_or_an_async_function_is_not_followed() {
        assert!(!traced(
            "function* label() { return intent('Save') }\nsink = label()\n"
        ));
        assert!(!traced(
            "async function label() { return intent('Save') }\nsink = label()\n"
        ));
        assert!(!traced(
            "const label = async () => intent('Save')\nsink = label()\n"
        ));
    }

    #[test]
    fn a_concise_arrow_that_gives_a_table_is_not_followed() {
        assert!(!traced(&format!(
            "{TABLE}const label = () => t\nsink = label()\n"
        )));
    }

    #[test]
    fn a_const_function_that_returns_other_text_is_not_followed() {
        assert!(!traced(
            "const label = function () { return 'Save' }\nsink = label()\n"
        ));
        assert!(!traced(
            "const label = () => { return 'Save' }\nsink = label()\n"
        ));
    }

    #[test]
    fn a_const_inside_a_const_function_is_followed() {
        assert!(traced(
            "const label = () => { const text = intent('Save'); return text }\nsink = label()\n"
        ));
    }

    #[test]
    fn a_function_declared_inside_a_function_is_followed() {
        assert!(traced(
            "function outer() { function inner() { return intent('Save') } return inner() }\nsink = outer()\n"
        ));
    }

    #[test]
    fn a_function_expression_is_followed_by_its_const_not_by_its_own_name() {
        let text = "const label = function own() { return intent('Save') }\n";
        assert_eq!(held_by(text, "label"), Some(Traced::Function));
        assert_eq!(held_by(text, "own"), None);
    }

    #[test]
    fn a_return_without_a_value_is_not_traced() {
        assert!(!traced(
            "function label(flag) { if (flag) return; return intent('Save') }\nsink = label(true)\n"
        ));
    }

    #[test]
    fn the_returns_of_functions_inside_a_function_do_not_count() {
        assert!(traced(
            "function label() {\n  function inner() { return 1 }\n  const arrow = () => { return 2 }\n  class Inner { method() { return 3 } }\n  return intent('Save')\n}\nsink = label()\n"
        ));
    }

    #[test]
    fn a_write_to_a_value_or_a_function_is_no_table_write() {
        assert_eq!(
            written("const save = intent('Save')\nfunction label() { return intent('Hi') }\nsave.x = 1\nlabel.y = 2\n"),
            Vec::<String>::new()
        );
    }

    #[test]
    fn a_write_to_an_object_that_holds_no_text_is_no_table_write() {
        // Such as one that is filled later, and shown nowhere.
        assert_eq!(
            written("const cache = {}\ncache[key] = value\ncache.a.b = value\ndelete cache[key]\n"),
            Vec::<String>::new()
        );
    }

    #[test]
    fn a_write_to_a_table_that_holds_no_text_in_another_is_no_table_write() {
        assert_eq!(
            written(
                "const cache = {}\nconst wrapper = { cache }\nwrapper.cache.item = 1\nwrapper['cache'].item = 1\n\
                 const t = { save: intent('Save'), options: {} }\nt.options.wide = true\n"
            ),
            Vec::<String>::new()
        );
    }

    #[test]
    fn a_table_put_in_an_object_that_held_no_text_is_written_through_it() {
        // A write through the object may change what the table shows.
        let labels = "const cache = {}\nconst labels = { title: intent('Title') }\n";
        for (text, found) in [
            (
                "cache.labels = labels\nuse(cache.labels.title = value)\n",
                &["cache.labels", "cache.labels.title"][..],
            ),
            (
                "cache[key] = labels\ndelete cache[key].title\n",
                &["cache[key]", "cache[key].title"],
            ),
            (
                "Object.assign(cache, { labels })\ncache.labels.title = value\n",
                &["cache.labels.title"],
            ),
            (
                "const wrapper = { cache }\nwrapper.cache.title = intent('Title')\n",
                &["wrapper.cache.title"],
            ),
        ] {
            assert_eq!(written(&format!("{labels}{text}")), found, "{text}");
        }
    }

    #[test]
    fn what_puts_no_text_in_an_object_that_held_none_writes_no_table() {
        let cache = "const cache = {}\n";
        for text in [
            "cache.count += intent('Title')\ncache.count = 1\n",
            "Object.assign(cache, { count: 1 })\ncache.count = 2\n",
            "const other = {}\ncache.other = other\ncache.other.count = 1\n",
            "Object.create(cache, { title: intent('Title') })\ncache.title = value\n",
            "const Object = { assign: (a) => a }\nObject.assign(cache, { title: intent('Title') })\ncache.title = value\n",
            "Reflect.assign(cache, { title: intent('Title') })\ncache.title = value\n",
            "Object.assign()\n",
        ] {
            assert_eq!(written(&format!("{cache}{text}")), Vec::<String>::new(), "{text}");
        }
    }

    #[test]
    fn a_write_through_a_computed_member_of_a_table_is_found() {
        assert_eq!(
            written(&format!("{TABLE}t['form'].title = 'x'\n")),
            ["t['form'].title"]
        );
    }

    #[test]
    fn a_destructuring_write_to_a_table_is_found() {
        assert_eq!(
            written(&format!(
                "{TABLE};[...t.rest] = []\n;({{ a: t.save }} = source)\n;({{ ...t.more }} = source)\n;[t.form = 'd'] = []\n"
            )),
            ["t.rest", "t.save", "t.more", "t.form"]
        );
    }

    #[test]
    fn a_delete_through_a_computed_or_an_optional_member_is_found() {
        assert_eq!(
            written(&format!(
                "{TABLE}delete t['save']\ndelete t?.save\ndelete t?.['form']\n"
            )),
            ["t['save']", "t?.save", "t?.['form']"]
        );
    }

    #[test]
    fn a_write_inside_another_expression_is_found() {
        assert_eq!(
            written(&format!("{TABLE}x = t.save = 'y'\n!(t.form = 'z')\n")),
            ["t.save", "t.form"]
        );
    }

    #[test]
    fn a_read_through_another_operator_is_no_write() {
        assert_eq!(
            written(&format!("{TABLE}typeof t.save\n!t.save\nvoid t.save\n")),
            Vec::<String>::new()
        );
    }

    #[test]
    fn a_loop_that_writes_a_table_is_found() {
        assert_eq!(
            written(&format!(
                "{TABLE}for (t.save in source) {{}}\nfor (t.form of list) {{}}\n"
            )),
            ["t.save", "t.form"]
        );
    }
}
