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
//! Code that writes a property of a table that holds text, by assignment,
//! `delete`, or an update, could put any text there, so it is found and
//! reported. So is code that puts such a table in another object, by
//! assignment or with `Object.assign()`: a write through that object would
//! change the table where nothing here sees it.

use std::collections::{BTreeMap, BTreeSet};

use oxc_ast::ast::{
    Argument, ArrayExpressionElement, ArrowFunctionExpression, AssignmentExpression,
    AssignmentTarget, AssignmentTargetMaybeDefault, AssignmentTargetProperty, BindingPattern,
    CallExpression, Class, Expression, ForInStatement, ForOfStatement, Function, FunctionBody,
    IdentifierReference, MemberExpression, ObjectPropertyKind, Program, PropertyKind,
    ReturnStatement, Statement, UnaryExpression, UnaryOperator, UpdateExpression,
    VariableDeclaration, VariableDeclarationKind,
};
use oxc_ast_visit::{walk, Visit};
use oxc_semantic::{IsGlobalReference, ScopeFlags, Scoping, SymbolId};
use oxc_span::{GetSpan, Span};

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

impl Traced {
    /// What a table holds at the property `name`, if it holds anything
    /// there.
    fn member(&self, name: &str) -> Option<&Self> {
        match self {
            Self::Table(entries) => entries.get(name),
            _ => None,
        }
    }

    /// Whether this is a table that holds text, itself or in a table in it.
    fn holds_text(&self) -> bool {
        self.any_member(&|held| matches!(held, Self::Value) || held.holds_text())
    }

    /// Whether this is a table with a member that `test` holds for.
    fn any_member(&self, test: &dyn Fn(&Self) -> bool) -> bool {
        matches!(self, Self::Table(entries) if entries.values().any(test))
    }
}

/// What a unit does with a table that holds text that may change the text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum TableUse {
    /// It writes a member of the table.
    Written,
    /// It puts the table in another object, through which a write is not
    /// found.
    Stored,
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

    /// What `program` does with the tables that hold text that may change
    /// the text, in source order: where a member it writes is, and where a
    /// table it puts in another object is given.
    pub(crate) fn table_uses(
        &self,
        program: &Program<'_>,
        scoping: &Scoping,
        intrinsics: &IntrinsicSymbols,
    ) -> BTreeSet<(Span, TableUse)> {
        let mut uses = Uses {
            reader: Reader {
                scoping,
                intrinsics,
            },
            traces: self,
            found: BTreeSet::new(),
        };
        uses.visit_program(program);
        uses.found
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
            Expression::StaticMemberExpression(member) if !member.optional => self
                .held(&member.object, traces)?
                .member(member.property.name.as_str())
                .cloned(),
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

/// Finds what a unit does with the tables that hold text that may change the
/// text.
///
/// A table that holds no text has none to lose, so a write to it is left
/// alone. What would bring text within its reach, a table that holds text put
/// in it, is found instead.
struct Uses<'w> {
    reader: Reader<'w>,
    traces: &'w Traces,
    found: BTreeSet<(Span, TableUse)>,
}

impl Uses<'_> {
    /// Whether `test` holds for what `expression` reads: what a name holds,
    /// or a member of it, as it is declared. A member read by a name that is
    /// known only when the code runs may be any of them.
    fn reads(&self, expression: &Expression<'_>, test: &dyn Fn(&Traced) -> bool) -> bool {
        if let Expression::Identifier(identifier) = transparent(expression) {
            return self
                .reader
                .symbol(identifier)
                .and_then(|symbol| self.traces.get(symbol))
                .is_some_and(test);
        }
        let Some(member) = member_of(expression) else {
            return false;
        };
        match member.static_property_name() {
            Some(name) => self.reads(member.object(), &|held| held.member(name).is_some_and(test)),
            None => self.reads(member.object(), &|held| held.any_member(test)),
        }
    }

    /// Note the write of `member` if it is one of a table that holds text,
    /// and return whether it is.
    fn wrote(&mut self, member: &MemberExpression<'_>) -> bool {
        let written = self.reads(member.object(), &Traced::holds_text);
        if written {
            self.found.insert((member.span(), TableUse::Written));
        }
        written
    }

    /// Note each table that holds text and that is put where `value` goes,
    /// or, for `members`, where the members of `value` go.
    fn stored(&mut self, value: &Expression<'_>, members: bool) {
        match transparent(value) {
            Expression::ConditionalExpression(conditional) => {
                self.stored(&conditional.consequent, members);
                self.stored(&conditional.alternate, members);
            }
            Expression::LogicalExpression(logical) => {
                self.stored(&logical.left, members);
                self.stored(&logical.right, members);
            }
            Expression::AssignmentExpression(assignment) => {
                self.stored(&assignment.right, members);
            }
            // The object, or the array, is made here, so what it is written
            // with is what it holds.
            Expression::ObjectExpression(object) => {
                for property in &object.properties {
                    match property {
                        ObjectPropertyKind::ObjectProperty(property) => {
                            self.stored(&property.value, false);
                        }
                        ObjectPropertyKind::SpreadProperty(spread) => {
                            self.stored(&spread.argument, true);
                        }
                    }
                }
            }
            Expression::ArrayExpression(array) => {
                for element in &array.elements {
                    match element {
                        ArrayExpressionElement::SpreadElement(spread) => {
                            self.stored(&spread.argument, true);
                        }
                        element => {
                            if let Some(element) = element.as_expression() {
                                self.stored(element, false);
                            }
                        }
                    }
                }
            }
            read => {
                let stored = if members {
                    self.reads(read, &|held| held.any_member(&Traced::holds_text))
                } else {
                    self.reads(read, &Traced::holds_text)
                };
                if stored {
                    self.found.insert((read.span(), TableUse::Stored));
                }
            }
        }
    }

    /// Note what giving `value` to `target` writes and stores, and return
    /// whether `target` puts it in an object, as `target()` does.
    fn given(&mut self, target: &AssignmentTarget<'_>, value: &Expression<'_>) -> bool {
        let puts = self.target(target);
        if puts {
            // A pattern takes the members of what it is given.
            self.stored(value, target.as_member_expression().is_none());
        }
        puts
    }

    /// Note each member of a table that holds text that `target` writes, and
    /// return whether it writes a member of anything else, which puts what it
    /// is given in another object.
    fn target(&mut self, target: &AssignmentTarget<'_>) -> bool {
        match target {
            AssignmentTarget::ArrayAssignmentTarget(array) => {
                let mut puts = false;
                for element in array.elements.iter().flatten() {
                    puts |= self.maybe_default(element);
                }
                if let Some(rest) = &array.rest {
                    puts |= self.target(&rest.target);
                }
                puts
            }
            AssignmentTarget::ObjectAssignmentTarget(object) => {
                let mut puts = false;
                for property in &object.properties {
                    match property {
                        AssignmentTargetProperty::AssignmentTargetPropertyIdentifier(_) => {}
                        AssignmentTargetProperty::AssignmentTargetPropertyProperty(property) => {
                            puts |= self.maybe_default(&property.binding);
                        }
                    }
                }
                if let Some(rest) = &object.rest {
                    puts |= self.target(&rest.target);
                }
                puts
            }
            other => other
                .as_member_expression()
                .is_some_and(|member| !self.wrote(member)),
        }
    }

    fn maybe_default(&mut self, target: &AssignmentTargetMaybeDefault<'_>) -> bool {
        match target {
            AssignmentTargetMaybeDefault::AssignmentTargetWithDefault(with) => {
                self.given(&with.binding, &with.init)
            }
            other => other
                .as_assignment_target()
                .is_some_and(|target| self.target(target)),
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
            && object.is_global_reference(self.reader.scoping)
    }
}

/// The member that `expression` reads, also in an optional chain.
fn member_of<'x, 'a>(expression: &'x Expression<'a>) -> Option<&'x MemberExpression<'a>> {
    match transparent(expression) {
        Expression::ChainExpression(chain) => chain.expression.as_member_expression(),
        other => other.as_member_expression(),
    }
}

impl<'a> Visit<'a> for Uses<'_> {
    fn visit_assignment_expression(&mut self, assignment: &AssignmentExpression<'a>) {
        self.given(&assignment.left, &assignment.right);
        walk::walk_assignment_expression(self, assignment);
    }

    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        if self.is_object_assign(&call.callee) {
            let mut arguments = call.arguments.iter().filter_map(Argument::as_expression);
            // An object made here is only what the call gives, as one with
            // spreads would be.
            if !matches!(
                arguments.next().map(transparent),
                Some(Expression::ObjectExpression(_))
            ) {
                for source in arguments {
                    self.stored(source, true);
                }
            }
        }
        walk::walk_call_expression(self, call);
    }

    fn visit_update_expression(&mut self, update: &UpdateExpression<'a>) {
        if let Some(member) = update.argument.as_member_expression() {
            self.wrote(member);
        }
        walk::walk_update_expression(self, update);
    }

    fn visit_unary_expression(&mut self, unary: &UnaryExpression<'a>) {
        if unary.operator == UnaryOperator::Delete {
            if let Some(member) = member_of(&unary.argument) {
                self.wrote(member);
            }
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

    /// What `text`, after the intrinsics' import, does with its tables that
    /// may change their text: the text of each place, and what is done there.
    fn uses(text: &str) -> Vec<(String, TableUse)> {
        let text = format!("{PRELUDE}{text}");
        let allocator = Allocator::default();
        let parsed = parse(&allocator, &text, Grammar::JsModule);
        let mut reporter = reporter(&text);
        let intrinsics = binding::scan(parsed.program, &bindings(), &mut reporter).unwrap();
        let scoping = parsed.semantic.scoping();
        let traces = Traces::of(parsed.program, scoping, &intrinsics, &BTreeMap::new());
        traces
            .table_uses(parsed.program, scoping, &intrinsics)
            .into_iter()
            .map(|(span, table_use)| {
                let place = &text[span.start as usize..span.end as usize];
                (place.to_owned(), table_use)
            })
            .collect()
    }

    /// The text of each place where `text` does `wanted` with a table.
    fn places(text: &str, wanted: TableUse) -> Vec<String> {
        uses(text)
            .into_iter()
            .filter_map(|(place, table_use)| (table_use == wanted).then_some(place))
            .collect()
    }

    /// The text of each member of a table that `text` writes.
    fn written(text: &str) -> Vec<String> {
        places(text, TableUse::Written)
    }

    /// The text of each table that `text`, after `TABLE` and an object that
    /// holds no text, puts in another object.
    fn stored(text: &str) -> Vec<String> {
        places(
            &format!("{TABLE}const cache = {{}}\n{text}"),
            TableUse::Stored,
        )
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
    fn a_write_to_a_member_a_table_lacks_changes_no_text() {
        // There is no such object, so the write throws.
        assert_eq!(
            written(&format!("{TABLE}t.other.title = 'x'\n")),
            Vec::<String>::new()
        );
    }

    #[test]
    fn a_write_through_a_name_known_at_run_time_is_found_where_it_may_reach_text() {
        let tables =
            "const t = { empty: {}, deep: { empty: {}, form: { title: intent('Title') } } }\n";
        assert_eq!(
            written(&format!(
                "{tables}t[a][b].title = 'x'\nt.empty[a] = 'x'\nt.deep.empty[a] = 'x'\n"
            )),
            ["t[a][b].title"]
        );
    }

    #[test]
    fn a_write_to_a_table_in_parentheses_is_found() {
        assert_eq!(
            written(&format!("{TABLE};(t).save = 'x'\n;(t.form).title = 'x'\n")),
            ["(t).save", "(t.form).title"]
        );
    }

    #[test]
    fn a_table_whose_text_is_all_in_a_table_in_it_holds_text() {
        assert_eq!(
            uses("const outer = { form: { title: intent('Title') } }\ndelete outer.form\nother.outer = outer\n"),
            [
                ("outer.form".to_owned(), TableUse::Written),
                ("outer".to_owned(), TableUse::Stored),
            ]
        );
    }

    #[test]
    fn a_table_put_in_another_object_is_found_whatever_the_object_is() {
        for text in [
            "cache.form = t\n",
            "cache[key] = t\n",
            "cache.a.b = t\n",
            "let state = { count: 1 }\nstate.form = t\n",
            "function fill(target) { target.form = t }\n",
            "class Page { #own; constructor() { this.#own = t } }\n",
        ] {
            assert_eq!(stored(text), ["t"], "{text}");
        }
    }

    #[test]
    fn a_table_put_in_another_object_is_found_whatever_puts_it_there() {
        for text in [
            "cache.form ??= t\n",
            "cache.form ||= t\n",
            "cache.form &&= t\n",
            "use(cache.form = t)\n",
            "[cache.form] = [t]\n",
            "[...cache.forms] = [t]\n",
            "[cache.form = t] = []\n",
            "[[cache.form]] = [[t]]\n",
            "({ form: cache.form } = { form: t })\n",
            "({ form: cache.form = t } = {})\n",
            "({ form: cache.form } = t)\n",
            "({ save: value, ...cache.rest } = t)\n",
            "Object.assign(cache, { form: t })\n",
            "Object.assign(cache, other, t)\n",
        ] {
            assert_eq!(stored(&format!(";{text}")), ["t"], "{text}");
        }
    }

    #[test]
    fn a_table_is_found_in_whatever_gives_it() {
        for (value, found) in [
            ("t.form", "t.form"),
            ("t['form']", "t['form']"),
            ("t?.form", "t?.form"),
            ("t[key]", "t[key]"),
            ("(t)", "t"),
            ("flag ? t : other", "t"),
            ("flag ? other : t", "t"),
            ("t ?? other", "t"),
            ("other || t", "t"),
            ("value = t", "t"),
            ("{ count: 1, form: t.form }", "t.form"),
            ("{ ...t }", "t"),
            ("{ ...{ form: t } }", "t"),
            ("[1, t.form]", "t.form"),
            ("[...[t]]", "t"),
        ] {
            assert_eq!(
                stored(&format!("cache.form = {value}\n")),
                [found],
                "{value}"
            );
        }
    }

    #[test]
    fn a_table_put_in_two_objects_at_once_is_found_once() {
        assert_eq!(stored("cache.a = cache.b = t\n"), ["t"]);
    }

    #[test]
    fn a_text_put_in_another_object_is_no_table() {
        for text in [
            "cache.title = intent('Title')\n",
            "cache.title = t.save\n",
            "cache.title = t.form[key]\n",
            "cache.title = t.other\n",
            "cache.labels = { title: intent('Title') }\n",
            "cache.labels = { save: t.save }\n",
        ] {
            assert_eq!(stored(text), Vec::<String>::new(), "{text}");
        }
    }

    #[test]
    fn a_copy_of_a_table_put_in_another_object_is_not_the_table() {
        for text in [
            "cache.form = { ...t.form }\n",
            "cache.form = structuredClone(t)\n",
            "Object.assign(cache, t.form)\n",
            ";({ title: cache.title } = t.form)\n",
            "cache.form = [...t.form]\n",
        ] {
            assert_eq!(stored(text), Vec::<String>::new(), "{text}");
        }
    }

    #[test]
    fn a_table_that_holds_no_text_may_be_put_anywhere() {
        assert_eq!(
            stored("const form = { options: {} }\ncache.form = form\nObject.assign(cache, form)\n"),
            Vec::<String>::new()
        );
    }

    #[test]
    fn a_table_given_to_a_name_is_put_in_no_object() {
        assert_eq!(
            stored("let current = t\ncurrent = t\n;[current] = [t]\n;({ current } = { current: t })\n;({ form: current = t } = {})\n"),
            Vec::<String>::new()
        );
    }

    #[test]
    fn a_table_put_in_a_table_that_holds_text_is_found_as_a_write() {
        assert_eq!(
            uses(&format!(
                "{TABLE}const other = {{ a: intent('A') }}\nt.form = other\n"
            )),
            [("t.form".to_owned(), TableUse::Written)]
        );
        // What else the same code puts the table in is found too.
        assert_eq!(
            uses(&format!(
                "{TABLE}const other = {{ a: intent('A') }}\n;[t.form, rest.form] = [other]\n"
            )),
            [
                ("t.form".to_owned(), TableUse::Written),
                ("other".to_owned(), TableUse::Stored),
            ]
        );
    }

    #[test]
    fn a_call_that_only_looks_like_object_assign_puts_nothing_in_an_object() {
        for text in [
            "Object.create(cache, { form: t })\n",
            "Reflect.assign(cache, { form: t })\n",
            "{ const Object = own; Object.assign(cache, { form: t }) }\n",
            "Object.assign()\n",
            "Object.assign(cache)\n",
        ] {
            assert_eq!(stored(text), Vec::<String>::new(), "{text}");
        }
    }

    #[test]
    fn a_table_copied_into_an_object_made_there_is_put_in_none_yet() {
        assert_eq!(
            stored("const copy = Object.assign({}, t)\nconst other = { ...t }\n"),
            Vec::<String>::new()
        );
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
    fn a_delete_of_a_member_in_parentheses_is_found() {
        assert_eq!(written(&format!("{TABLE}delete (t.save)\n")), ["t.save"]);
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
