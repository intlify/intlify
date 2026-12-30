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

use std::collections::BTreeMap;
use std::sync::Arc;

use oxc_ast::ast::{
    ArrowFunctionExpression, BindingPattern, Class, Expression, Function, FunctionBody,
    IdentifierReference, ObjectPropertyKind, Program, PropertyKind, ReturnStatement, Statement,
    VariableDeclaration, VariableDeclarationKind,
};
use oxc_ast_visit::{walk, Visit};
use oxc_semantic::{ScopeFlags, Scoping, SymbolId};

use crate::binding::{Intrinsic, IntrinsicSymbols};
use crate::syntax::transparent;

/// What a name holds, as far as a value at a sink is traced through it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Traced {
    /// A value an `intent()` or `noIntent()` call gave.
    Value,
    /// A function every `return` of which gives such a value.
    Function,
    /// An object literal of such values and further such objects.
    Table(Table),
}

/// What an object literal holds, by property name. Its clones share it, so
/// that a table many others hold is there once.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Table {
    entries: Arc<BTreeMap<String, Traced>>,
    /// Whether it holds text, itself or in a table in it.
    holds_text: bool,
}

impl From<BTreeMap<String, Traced>> for Traced {
    fn from(entries: BTreeMap<String, Traced>) -> Self {
        let holds_text = entries
            .values()
            .any(|held| matches!(held, Self::Value) || held.holds_text());
        Self::Table(Table {
            entries: Arc::new(entries),
            holds_text,
        })
    }
}

impl Traced {
    /// What a table holds at the property `name`, if it holds anything
    /// there.
    pub(super) fn member(&self, name: &str) -> Option<&Self> {
        match self {
            Self::Table(table) => table.entries.get(name),
            _ => None,
        }
    }

    /// What a table holds, by property name. Nothing else has members.
    pub(super) fn members(&self) -> impl Iterator<Item = (&str, &Self)> {
        let table = match self {
            Self::Table(table) => Some(table),
            _ => None,
        };
        table
            .into_iter()
            .flat_map(|table| table.entries.iter())
            .map(|(name, held)| (name.as_str(), held))
    }

    /// Whether this is a table that holds text, itself or in a table in it.
    pub(super) fn holds_text(&self) -> bool {
        matches!(self, Self::Table(table) if table.holds_text)
    }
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

    /// Whether some binding holds a table that holds text.
    pub(super) fn any_table_holds_text(&self) -> bool {
        self.by_symbol.values().any(Traced::holds_text)
    }

    /// What the binding `symbol` holds, if anything traced.
    pub(crate) fn get(&self, symbol: SymbolId) -> Option<&Traced> {
        self.by_symbol.get(&symbol)
    }

    /// What the name `identifier` reads holds, if anything traced.
    pub(super) fn named(
        &self,
        identifier: &IdentifierReference<'_>,
        scoping: &Scoping,
    ) -> Option<&Traced> {
        self.get(value_symbol(identifier, scoping)?)
    }
}

/// The binding whose value `identifier` reads, if it reads one.
fn value_symbol(identifier: &IdentifierReference<'_>, scoping: &Scoping) -> Option<SymbolId> {
    let reference = scoping.get_reference(identifier.reference_id.get()?);
    if !reference.is_value() {
        return None;
    }
    reference.symbol_id()
}

/// Reads expressions against what the bindings hold.
struct Reader<'r> {
    scoping: &'r Scoping,
    intrinsics: &'r IntrinsicSymbols,
}

impl Reader<'_> {
    /// What `expression` gives, if it is traced.
    fn held(&self, expression: &Expression<'_>, traces: &Traces) -> Option<Traced> {
        match transparent(expression) {
            Expression::CallExpression(call) if !call.optional => {
                let Expression::Identifier(callee) = transparent(&call.callee) else {
                    return None;
                };
                let symbol = value_symbol(callee, self.scoping)?;
                match self.intrinsics.get(symbol) {
                    Some(Intrinsic::Intent | Intrinsic::NoIntent) => Some(Traced::Value),
                    Some(_) => None,
                    None => {
                        (traces.get(symbol) == Some(&Traced::Function)).then_some(Traced::Value)
                    }
                }
            }
            Expression::Identifier(identifier) => match traces.named(identifier, self.scoping)? {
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
                Some(properties.into())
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

    /// A chain of tables that starts at `first`, each of which holds the one
    /// before it twice, so that a copy of each would double with every line.
    fn doubled(first: &str) -> String {
        let chain = (1..=60).map(|level| {
            let before = level - 1;
            format!("const t{level} = {{ left: t{before}, right: t{before} }}\n")
        });
        format!("const t0 = {first}\n{}", chain.collect::<String>())
    }

    #[test]
    fn a_table_that_others_hold_many_times_is_there_once() {
        let text = doubled("{ save: intent('Save') }");
        let path = ".left.right".repeat(30);
        assert!(traced(&format!("{text}sink = t60{path}.save\n")));
        assert!(!traced(&format!("{text}sink = t60{path}.cancel\n")));
        assert!(held_by(&text, "t60").unwrap().holds_text());
    }

    #[test]
    fn a_table_of_tables_without_text_is_told_from_one_with_text() {
        assert!(!held_by(&doubled("{}"), "t60").unwrap().holds_text());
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
}
