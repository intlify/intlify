// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! Which strings the code formats itself.
//!
//! A message formats a date or a number in the locale it is shown in, so it
//! takes the value itself. A string formatted before the message gets it
//! keeps the form it was given, whichever locale the message is shown in.
//! This finds such strings by the names of the methods that give them: no
//! type is known, and a method of one of these names formats, whatever has
//! it.
//!
//! What is made of such a string is one too: through parentheses and type
//! assertions, `await`, a template, `+`, an assignment, a comma, a
//! conditional or a logical expression, an array, and a method that makes
//! text of what it is called on or given, such as `replace()` and `join()`.
//! So is what a name gives, of this unit or of one it is imported from: a
//! variable, by each value it is given; a function, once it is called, by
//! what some `return` of it gives; and a member of an object, of a class, or
//! of a module, by its name.
//!
//! Nothing else is followed: not what a function is given as a parameter,
//! an object in an object or one a function returns, a member of what `new`
//! makes, nor what a function of a library gives. So
//! `Number(price.toFixed(2))` is a number again, and what `noIntent()` holds
//! is the author's decision.
//!
//! Each value a use gives a message that is such a string is warned about,
//! at the value, with the name of the parameter it is given as.

use std::collections::{BTreeMap, BTreeSet};

use intlify_authoring::{Diagnostic, DiagnosticOrigin, ReasonFamily, Region, Severity, Stage};
use oxc_ast::ast::{
    Argument, ArrayExpressionElement, AssignmentExpression, AssignmentTarget, BinaryOperator,
    BindingPattern, CallExpression, ChainElement, Class, ClassElement, ExportDefaultDeclaration,
    Expression, ForOfStatement, ForStatementLeft, Function, FunctionBody, IdentifierReference,
    MemberExpression, MethodDefinitionKind, ObjectExpression, ObjectPropertyKind, Program,
    PropertyKind, ReturnStatement, Statement, VariableDeclarator,
};
use oxc_ast::AstKind;
use oxc_ast_visit::{walk, Visit};
use oxc_semantic::{ScopeFlags, Scoping, SymbolId};
use oxc_span::{GetSpan, Span};

use crate::binding::{Intrinsic, IntrinsicSymbols};
use crate::detail;
use crate::parse::Parsed;
use crate::producer::failure::ProducerFailure;
use crate::producer::report::Reporter;
use crate::span::SpanReporter;
use crate::syntax::transparent;
use crate::undecided::{COMPOSITIONS, SEARCHES};

/// How many nodes the walk enters between two cancellation probes.
const PROBE_INTERVAL: u32 = 1024;

/// The methods that give a value as text in one form: those of a number, a
/// date and the formatters of `Intl`.
const FORMATTERS: [&str; 12] = [
    "format",
    "formatRange",
    "formatRangeToParts",
    "formatToParts",
    "toDateString",
    "toFixed",
    "toLocaleDateString",
    "toLocaleString",
    "toLocaleTimeString",
    "toPrecision",
    "toTimeString",
    "toUTCString",
];

/// The methods whose value is made of what the function they are given
/// returns.
const CALLERS: [&str; 5] = ["flatMap", "map", "reduce", "reduceRight", "then"];

/// The methods that put what they are given into what they are called on.
const PUSHES: [&str; 2] = ["push", "unshift"];

/// The most calls in a row that are followed: a function that makes one, as
/// in `money('EUR')(total)`.
const MOST_CALLS: u8 = 2;

/// The most ways the names of a unit are passed on in, which only a unit
/// that names many members by many names reaches: past it, no more are.
const MOST_WAYS: usize = 1 << 17;

/// Warn at each value a use of `parsed` gives a message that is a string the
/// code formats, given what the names the unit imports give, by local name.
pub(crate) fn warn<C>(
    parsed: &Parsed<'_>,
    intrinsics: &IntrinsicSymbols,
    imported: &BTreeMap<String, Ways>,
    reporter: &mut Reporter,
    cancelled: &C,
) -> Result<(), ProducerFailure>
where
    C: Fn() -> bool + ?Sized,
{
    let scoping = parsed.semantic.scoping();
    let mut survey = survey(parsed.program, scoping, intrinsics, cancelled)?;
    let given = std::mem::take(&mut survey.given);
    if given.is_empty() {
        return Ok(());
    }
    let root = scoping.root_scope_id();
    let imported = imported
        .iter()
        .filter_map(|(name, ways)| {
            scoping
                .get_binding(root, name.as_str().into())
                .map(|symbol| (symbol, ways.clone()))
        })
        .collect();
    let formats = Formats::settle(survey, imported);
    for value in given.iter().filter(|value| formats.make(&value.makings)) {
        let region = Region::new(reporter.source().clone(), reporter.range(value.span)?)
            .map_err(|_| reporter.invariant())?;
        reporter.push(
            Diagnostic::new(
                Stage::HostDiscovery,
                DiagnosticOrigin::Authoring(ReasonFamily::AuthoringFormUnsupported),
                Severity::Warning,
                region,
            )
            .with_detail(detail::value_preformatted())
            .with_parameter(&value.name),
        )?;
    }
    Ok(())
}

/// One way a name gives a string the code formats.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Way {
    /// The member of it that gives one, or none when it does so itself.
    pub(crate) member: Option<String>,
    /// How many times that is called to give one: never when it is such a
    /// string, and once when it is a function that returns one.
    pub(crate) calls: u8,
}

/// Each way a name gives one.
pub(crate) type Ways = BTreeSet<Way>;

/// What the object whose members are `members`, each with the ways it gives
/// such a string, gives one by: its members alone, not theirs.
pub(crate) fn ways_of_members<'m>(members: impl Iterator<Item = (&'m str, &'m Ways)>) -> Ways {
    members
        .flat_map(|(name, ways)| {
            ways.iter()
                .filter(|way| way.member.is_none())
                .map(|way| Way {
                    member: Some(name.to_owned()),
                    calls: way.calls,
                })
        })
        .collect()
}

/// What a unit names, to use or to export.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Holder {
    /// What a binding of the unit holds.
    Binding(SymbolId),
    /// What the unit exports by default without a name.
    Default,
}

/// What may make an expression give such a string.
#[derive(Debug, Clone, Default)]
struct Makings {
    /// Whether a method that formats does.
    formats: bool,
    /// The names it is made of, each by the way it has to give one.
    names: Vec<(SymbolId, Way)>,
}

impl Makings {
    /// What may make `expression` give one once it is called `calls` times.
    fn of(expression: &Expression<'_>, calls: u8, scoping: &Scoping) -> Self {
        let mut makings = Self::default();
        makings.add(expression, calls, scoping);
        makings
    }

    /// What may make what `function` returns give one, called `calls` times.
    fn returned(function: &Function<'_>, calls: u8, scoping: &Scoping) -> Self {
        let mut makings = Self::default();
        makings.add_function(function, calls, scoping);
        makings
    }

    /// Whether nothing can.
    fn is_empty(&self) -> bool {
        !self.formats && self.names.is_empty()
    }

    fn add(&mut self, expression: &Expression<'_>, calls: u8, scoping: &Scoping) {
        // A long concatenation nests on its left, so what is left to read is
        // kept here rather than on the stack.
        let mut left = vec![(expression, calls)];
        while let Some((expression, calls)) = left.pop() {
            match transparent(expression) {
                Expression::Identifier(name) => self.add_name(name, None, calls, scoping),
                Expression::CallExpression(call) => add_call(call, calls, &mut left),
                Expression::ChainExpression(chain) => match &chain.expression {
                    ChainElement::CallExpression(call) => add_call(call, calls, &mut left),
                    other => {
                        left.extend(self.add_member(other.as_member_expression(), calls, scoping));
                    }
                },
                Expression::FunctionExpression(function) if calls > 0 => {
                    self.add_function(function, calls - 1, scoping);
                }
                Expression::ArrowFunctionExpression(arrow) if calls > 0 => {
                    match arrow.body.statements.first() {
                        Some(Statement::ExpressionStatement(statement)) if arrow.expression => {
                            left.push((&statement.expression, calls - 1));
                        }
                        _ => self.add_returned(&arrow.body, calls - 1, scoping),
                    }
                }
                Expression::TemplateLiteral(template) if calls == 0 => {
                    left.extend(template.expressions.iter().map(|part| (part, 0)));
                }
                Expression::BinaryExpression(binary)
                    if calls == 0 && binary.operator == BinaryOperator::Addition =>
                {
                    left.extend([(&binary.left, 0), (&binary.right, 0)]);
                }
                Expression::ArrayExpression(array) if calls == 0 => {
                    left.extend(array.elements.iter().filter_map(|element| {
                        let element = match element {
                            ArrayExpressionElement::SpreadElement(spread) => Some(&spread.argument),
                            other => other.as_expression(),
                        };
                        element.map(|element| (element, 0))
                    }));
                }
                other => {
                    left.extend(passed_on(other).into_iter().map(|one| (one, calls)));
                    left.extend(self.add_member(other.as_member_expression(), calls, scoping));
                }
            }
        }
    }

    fn add_name(
        &mut self,
        name: &IdentifierReference<'_>,
        member: Option<&str>,
        calls: u8,
        scoping: &Scoping,
    ) {
        self.names.extend(symbol_of(name, scoping).map(|symbol| {
            let member = member.map(str::to_owned);
            (symbol, Way { member, calls })
        }));
    }

    /// Add what reading `member` gives, or give back what is left to read of
    /// it: what has it, when that is an array and it is one of its elements.
    fn add_member<'x, 'a>(
        &mut self,
        member: Option<&'x MemberExpression<'a>>,
        calls: u8,
        scoping: &Scoping,
    ) -> Option<(&'x Expression<'a>, u8)> {
        let member = member?;
        let Some(name) = member.static_property_name() else {
            return (calls == 0).then(|| (member.object(), 0));
        };
        if calls == 1 && FORMATTERS.contains(&name) {
            self.formats = true;
        } else if let Expression::Identifier(object) = transparent(member.object()) {
            self.add_name(object, Some(name), calls, scoping);
        }
        None
    }

    /// Add what `function` returns, unless it is a generator.
    fn add_function(&mut self, function: &Function<'_>, calls: u8, scoping: &Scoping) {
        if let Some(body) = function.body.as_ref().filter(|_| !function.generator) {
            self.add_returned(body, calls, scoping);
        }
    }

    /// Add what each `return` of `body`, a function's, gives.
    fn add_returned(&mut self, body: &FunctionBody<'_>, calls: u8, scoping: &Scoping) {
        Returns {
            scoping,
            calls,
            makings: self,
        }
        .visit_statements(&body.statements);
    }
}

/// Leave to read what `call` gives: what is called, once more than the call
/// itself is; and what a method that makes text of it is called on or given.
fn add_call<'x, 'a>(
    call: &'x CallExpression<'a>,
    calls: u8,
    left: &mut Vec<(&'x Expression<'a>, u8)>,
) {
    if calls < MOST_CALLS {
        left.push((&call.callee, calls + 1));
    }
    let Some(member) = transparent(&call.callee).as_member_expression() else {
        return;
    };
    let name = member.static_property_name().unwrap_or_default();
    if calls > 0 {
        // `format.bind(formatter)` is called as `format` is.
        left.extend((name == "bind").then(|| (member.object(), calls)));
        return;
    }
    if SEARCHES.contains(&name) {
        return;
    }
    left.push((member.object(), 0));
    let mut given = call.arguments.iter().filter_map(Argument::as_expression);
    if CALLERS.contains(&name) {
        left.extend(given.next().map(|function| (function, 1)));
    } else if COMPOSITIONS.contains(&name) {
        left.extend(given.map(|text| (text, 0)));
    }
}

/// The expressions one of which `expression` is, when it only chooses one or
/// passes one on.
fn passed_on<'x, 'a>(expression: &'x Expression<'a>) -> Vec<&'x Expression<'a>> {
    match expression {
        Expression::AwaitExpression(awaited) => vec![&awaited.argument],
        Expression::AssignmentExpression(assignment) => vec![&assignment.right],
        Expression::ConditionalExpression(conditional) => {
            vec![&conditional.consequent, &conditional.alternate]
        }
        Expression::LogicalExpression(logical) => vec![&logical.left, &logical.right],
        Expression::SequenceExpression(sequence) => {
            sequence.expressions.last().into_iter().collect()
        }
        _ => Vec::new(),
    }
}

fn symbol_of(name: &IdentifierReference<'_>, scoping: &Scoping) -> Option<SymbolId> {
    let reference = name.reference_id.get()?;
    scoping.get_reference(reference).symbol_id()
}

/// How each name of a unit gives a string the code formats, for those that
/// do.
#[derive(Debug, Default)]
pub(crate) struct Formats {
    ways: BTreeMap<Holder, Ways>,
}

impl Formats {
    /// Decide what each name of `program` gives, given what the names it
    /// imports give, `imported`.
    pub(crate) fn of(
        program: &Program<'_>,
        scoping: &Scoping,
        imported: BTreeMap<SymbolId, Ways>,
    ) -> Self {
        survey(program, scoping, &IntrinsicSymbols::default(), &|| false)
            .map(|survey| Self::settle(survey, imported))
            .unwrap_or_default()
    }

    /// Decide what each name `survey` found gives, given what the imports
    /// give.
    fn settle(survey: Survey, imported: BTreeMap<SymbolId, Ways>) -> Self {
        // Each name leads to those made of it, so what one gives is passed
        // on once, whichever order they are written in.
        let mut leads: BTreeMap<(Holder, Way), Vec<(Holder, Way)>> = BTreeMap::new();
        let mut reached: Vec<(Holder, Way)> = imported
            .into_iter()
            .flat_map(|(symbol, ways)| {
                ways.into_iter()
                    .map(move |way| (Holder::Binding(symbol), way))
            })
            .collect();
        for (name, makings) in survey.names {
            if makings.formats {
                reached.push(name.clone());
            }
            for (made_of, way) in makings.names {
                leads
                    .entry((Holder::Binding(made_of), way))
                    .or_default()
                    .push(name.clone());
            }
        }
        let mut renamed: BTreeMap<Holder, Vec<Holder>> = BTreeMap::new();
        for (name, holder) in survey.same {
            renamed
                .entry(Holder::Binding(name))
                .or_default()
                .push(holder);
        }
        let mut formats = Self::default();
        let mut passed = 0;
        while let Some((holder, way)) = reached.pop() {
            let ways = formats.ways.entry(holder).or_default();
            if passed == MOST_WAYS || !ways.insert(way.clone()) {
                continue;
            }
            passed += 1;
            for same in renamed.get(&holder).into_iter().flatten() {
                reached.push((*same, way.clone()));
            }
            reached.extend(leads.remove(&(holder, way)).unwrap_or_default());
        }
        formats
    }

    /// The ways `holder` gives such a string, if it does.
    pub(crate) fn get(&self, holder: Holder) -> Option<&Ways> {
        self.ways.get(&holder)
    }

    /// Whether an expression made of `makings` gives one.
    fn make(&self, makings: &Makings) -> bool {
        makings.formats
            || makings.names.iter().any(|(symbol, way)| {
                self.get(Holder::Binding(*symbol))
                    .is_some_and(|ways| ways.contains(way))
            })
    }
}

/// A value a use gives a message, which may be a string the code formats.
#[derive(Debug)]
struct Given {
    /// The parameter it is given as.
    name: String,
    span: Span,
    makings: Makings,
}

/// What one walk of a unit found.
#[derive(Debug, Default)]
struct Survey {
    given: Vec<Given>,
    /// Each way a name may give such a string, and what may make it do so.
    names: Vec<((Holder, Way), Makings)>,
    /// Each name another holds what it holds, members and all, by both.
    same: Vec<(SymbolId, Holder)>,
}

/// Find each value the uses of `program` give a message, and what each of
/// its names may be.
fn survey<C>(
    program: &Program<'_>,
    scoping: &Scoping,
    intrinsics: &IntrinsicSymbols,
    cancelled: &C,
) -> Result<Survey, ProducerFailure>
where
    C: Fn() -> bool + ?Sized,
{
    let mut surveyor = Surveyor {
        scoping,
        intrinsics,
        found: Survey::default(),
        visited: 0,
        cancelled,
        stopped: false,
    };
    surveyor.visit_program(program);
    if surveyor.stopped {
        return Err(ProducerFailure::Cancelled);
    }
    Ok(surveyor.found)
}

struct Surveyor<'s, C: ?Sized> {
    scoping: &'s Scoping,
    intrinsics: &'s IntrinsicSymbols,
    found: Survey,
    visited: u32,
    cancelled: &'s C,
    stopped: bool,
}

impl<C> Surveyor<'_, C>
where
    C: Fn() -> bool + ?Sized,
{
    /// Note that `makings` may make `holder`, or `member` of it, give such a
    /// string once it is called `calls` times.
    fn note(&mut self, holder: Holder, member: Option<&str>, calls: u8, makings: Makings) {
        if !makings.is_empty() {
            let member = member.map(str::to_owned);
            self.found
                .names
                .push(((holder, Way { member, calls }), makings));
        }
    }

    /// Note that `holder`, or `member` of it, may be `value`.
    fn give(&mut self, holder: Holder, member: Option<&str>, value: &Expression<'_>) {
        for calls in 0..=MOST_CALLS {
            self.note(
                holder,
                member,
                calls,
                Makings::of(value, calls, self.scoping),
            );
        }
    }

    /// Note that `holder`, or `member` of it, is `function`, or what it
    /// returns when it is a `getter`.
    fn give_function(
        &mut self,
        holder: Holder,
        member: Option<&str>,
        function: &Function<'_>,
        getter: bool,
    ) {
        let own = u8::from(!getter);
        for calls in own..=MOST_CALLS {
            let makings = Makings::returned(function, calls - own, self.scoping);
            self.note(holder, member, calls, makings);
        }
    }

    /// Note that `holder` may be `value`, with the members it has.
    fn hold(&mut self, holder: Holder, value: &Expression<'_>) {
        self.give(holder, None, value);
        let mut left = vec![value];
        while let Some(value) = left.pop() {
            match transparent(value) {
                Expression::Identifier(name) => {
                    let name = symbol_of(name, self.scoping);
                    self.found.same.extend(name.map(|name| (name, holder)));
                }
                Expression::ObjectExpression(object) => self.hold_object(holder, object),
                Expression::ClassExpression(class) => self.hold_class(holder, class),
                other => left.extend(passed_on(other)),
            }
        }
    }

    /// Note each member `object` gives `holder`.
    fn hold_object(&mut self, holder: Holder, object: &ObjectExpression<'_>) {
        for property in &object.properties {
            let property = match property {
                ObjectPropertyKind::ObjectProperty(property) => property,
                ObjectPropertyKind::SpreadProperty(spread) => {
                    if let Expression::Identifier(name) = transparent(&spread.argument) {
                        let name = symbol_of(name, self.scoping);
                        self.found.same.extend(name.map(|name| (name, holder)));
                    }
                    continue;
                }
            };
            let Some(member) = property.key.static_name() else {
                continue;
            };
            match (property.kind, &property.value) {
                (PropertyKind::Init, value) => self.give(holder, Some(&member), value),
                (PropertyKind::Get, Expression::FunctionExpression(getter)) => {
                    self.give_function(holder, Some(&member), getter, true);
                }
                _ => {}
            }
        }
    }

    /// Note each static member `class` gives `holder`.
    fn hold_class(&mut self, holder: Holder, class: &Class<'_>) {
        for element in class.body.body.iter().filter(|element| element.r#static()) {
            let Some(member) = element.static_name() else {
                continue;
            };
            match element {
                ClassElement::PropertyDefinition(property) => {
                    if let Some(value) = &property.value {
                        self.give(holder, Some(&member), value);
                    }
                }
                ClassElement::MethodDefinition(method) => {
                    let getter = method.kind == MethodDefinitionKind::Get;
                    self.give_function(holder, Some(&member), &method.value, getter);
                }
                _ => {}
            }
        }
    }

    /// Note what each name `pattern` binds may be, of `value`.
    fn bind(&mut self, pattern: &BindingPattern<'_>, value: &Expression<'_>) {
        match pattern {
            BindingPattern::BindingIdentifier(name) => {
                if let Some(symbol) = name.symbol_id.get() {
                    self.hold(Holder::Binding(symbol), value);
                }
            }
            BindingPattern::ObjectPattern(object) => {
                for property in &object.properties {
                    let binding = property.value.get_binding_identifier();
                    let (Some(member), Some(symbol)) = (
                        property.key.static_name(),
                        binding.and_then(|binding| binding.symbol_id.get()),
                    ) else {
                        continue;
                    };
                    self.take(Holder::Binding(symbol), &member, value);
                    if let BindingPattern::AssignmentPattern(default) = &property.value {
                        self.hold(Holder::Binding(symbol), &default.right);
                    }
                }
            }
            BindingPattern::ArrayPattern(array) => {
                let makings = Makings::of(value, 0, self.scoping);
                for element in array.elements.iter().flatten() {
                    self.bind_element(element, &makings);
                }
            }
            BindingPattern::AssignmentPattern(_) => {}
        }
    }

    /// Note that `holder` is the member `member` of `value`.
    fn take(&mut self, holder: Holder, member: &str, value: &Expression<'_>) {
        if FORMATTERS.contains(&member) {
            let formats = Makings {
                formats: true,
                names: Vec::new(),
            };
            self.note(holder, None, 1, formats);
        }
        let mut left = vec![value];
        while let Some(value) = left.pop() {
            if let Expression::Identifier(name) = transparent(value) {
                for calls in 0..=MOST_CALLS {
                    let mut makings = Makings::default();
                    makings.add_name(name, Some(member), calls, self.scoping);
                    self.note(holder, None, calls, makings);
                }
            } else {
                left.extend(passed_on(transparent(value)));
            }
        }
    }

    /// Note that the name `pattern` is, when it is one, is an element of the
    /// array `makings` make.
    fn bind_element(&mut self, pattern: &BindingPattern<'_>, makings: &Makings) {
        let binding = pattern.get_binding_identifier();
        if let Some(symbol) = binding.and_then(|binding| binding.symbol_id.get()) {
            self.note(Holder::Binding(symbol), None, 0, makings.clone());
        }
    }

    /// The parameter object a call gives a message, if it is a direct call
    /// of `intent()` or `intentNodes()` that gives one.
    fn parameters<'x, 'a>(&self, call: &'x CallExpression<'a>) -> Option<&'x Argument<'a>> {
        let Expression::Identifier(callee) = &call.callee else {
            return None;
        };
        match self.intrinsics.get(symbol_of(callee, self.scoping)?)? {
            Intrinsic::Intent => call.arguments.get(1),
            Intrinsic::IntentNodes => call.arguments.get(2),
            Intrinsic::Mf2 | Intrinsic::NoIntent => None,
        }
    }
}

impl<'a, C> Visit<'a> for Surveyor<'_, C>
where
    C: Fn() -> bool + ?Sized,
{
    fn enter_node(&mut self, _kind: AstKind<'a>) {
        self.visited = self.visited.wrapping_add(1);
        if self.visited.is_multiple_of(PROBE_INTERVAL) && !self.stopped {
            self.stopped = (self.cancelled)();
        }
    }

    fn visit_statement(&mut self, statement: &Statement<'a>) {
        if !self.stopped {
            walk::walk_statement(self, statement);
        }
    }

    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        if let Some(Expression::ObjectExpression(object)) = self
            .parameters(call)
            .and_then(Argument::as_expression)
            .map(transparent)
        {
            for property in &object.properties {
                let ObjectPropertyKind::ObjectProperty(property) = property else {
                    continue;
                };
                let makings = Makings::of(&property.value, 0, self.scoping);
                if let Some(name) = property.key.static_name().filter(|_| !makings.is_empty()) {
                    self.found.given.push(Given {
                        name: name.into_owned(),
                        span: property.value.span(),
                        makings,
                    });
                }
            }
        }
        if let Some((array, name)) = member_of_name(call.callee.as_member_expression()) {
            if PUSHES.contains(&name) {
                if let Some(array) = symbol_of(array, self.scoping) {
                    for value in call.arguments.iter().filter_map(Argument::as_expression) {
                        let makings = Makings::of(value, 0, self.scoping);
                        self.note(Holder::Binding(array), None, 0, makings);
                    }
                }
            }
        }
        walk::walk_call_expression(self, call);
    }

    fn visit_variable_declarator(&mut self, declarator: &VariableDeclarator<'a>) {
        if let Some(value) = &declarator.init {
            self.bind(&declarator.id, value);
        }
        walk::walk_variable_declarator(self, declarator);
    }

    fn visit_for_of_statement(&mut self, statement: &ForOfStatement<'a>) {
        if let ForStatementLeft::VariableDeclaration(declaration) = &statement.left {
            let makings = Makings::of(&statement.right, 0, self.scoping);
            for declarator in &declaration.declarations {
                self.bind_element(&declarator.id, &makings);
            }
        }
        walk::walk_for_of_statement(self, statement);
    }

    fn visit_assignment_expression(&mut self, assignment: &AssignmentExpression<'a>) {
        let operator = assignment.operator;
        if operator.is_assign() || operator.is_logical() || operator.as_str() == "+=" {
            if let AssignmentTarget::AssignmentTargetIdentifier(name) = &assignment.left {
                if let Some(symbol) = symbol_of(name, self.scoping) {
                    self.hold(Holder::Binding(symbol), &assignment.right);
                }
            } else if let Some((object, member)) =
                member_of_name(assignment.left.as_member_expression())
            {
                if let Some(symbol) = symbol_of(object, self.scoping) {
                    self.give(Holder::Binding(symbol), Some(member), &assignment.right);
                }
            }
        }
        walk::walk_assignment_expression(self, assignment);
    }

    fn visit_export_default_declaration(&mut self, export: &ExportDefaultDeclaration<'a>) {
        if let Some(value) = export.declaration.as_expression() {
            self.hold(Holder::Default, value);
        }
        walk::walk_export_default_declaration(self, export);
    }

    fn visit_function(&mut self, function: &Function<'a>, flags: ScopeFlags) {
        if function.is_declaration() {
            let name = function.id.as_ref().and_then(|id| id.symbol_id.get());
            let holder = name.map_or(Holder::Default, Holder::Binding);
            self.give_function(holder, None, function, false);
        }
        walk::walk_function(self, function, flags);
    }

    fn visit_class(&mut self, class: &Class<'a>) {
        if class.is_declaration() {
            let name = class.id.as_ref().and_then(|id| id.symbol_id.get());
            self.hold_class(name.map_or(Holder::Default, Holder::Binding), class);
        }
        walk::walk_class(self, class);
    }
}

/// The name whose member `member` is, and the member's own, when both are
/// spelled: `name.member`.
fn member_of_name<'x, 'a>(
    member: Option<&'x MemberExpression<'a>>,
) -> Option<(&'x IdentifierReference<'a>, &'x str)> {
    let member = member?;
    let Expression::Identifier(object) = transparent(member.object()) else {
        return None;
    };
    Some((object, member.static_property_name()?))
}

/// Reads the `return` statements of one body, not those of the functions
/// inside it.
struct Returns<'r, 's> {
    scoping: &'s Scoping,
    calls: u8,
    makings: &'r mut Makings,
}

impl<'a> Visit<'a> for Returns<'_, '_> {
    fn visit_return_statement(&mut self, statement: &ReturnStatement<'a>) {
        if let Some(value) = &statement.argument {
            self.makings.add(value, self.calls, self.scoping);
        }
    }

    fn visit_expression(&mut self, _expression: &Expression<'a>) {}

    fn visit_function(&mut self, _function: &Function<'a>, _flags: ScopeFlags) {}
}

#[cfg(test)]
mod tests {
    use intlify_authoring::Location;
    use oxc_allocator::Allocator;

    use super::*;
    use crate::binding;
    use crate::grammar::Grammar;
    use crate::test_support::{nodes_profile, parse, reporter, NODES_PRELUDE};

    /// A way itself or a member gives one, called so many times.
    fn way(member: Option<&str>, calls: u8) -> Way {
        Way {
            member: member.map(str::to_owned),
            calls,
        }
    }

    /// Each value `body`, after the intrinsics' import, gives a message and
    /// the check warns at: the parameter and the value's text. The names it
    /// imports give what `imported` says.
    fn warned_with(body: &str, imported: &[(&str, Way)]) -> Vec<(String, String)> {
        let text = format!("{NODES_PRELUDE}{body}");
        let arena = Allocator::default();
        let parsed = parse(&arena, &text, Grammar::TsModule);
        let mut reporter = reporter(&text);
        let intrinsics =
            binding::scan(parsed.program, nodes_profile().binding_set(), &mut reporter).unwrap();
        let mut ways: BTreeMap<String, Ways> = BTreeMap::new();
        for (name, way) in imported {
            ways.entry((*name).to_owned())
                .or_default()
                .insert(way.clone());
        }
        warn(&parsed, &intrinsics, &ways, &mut reporter, &|| false).unwrap();
        reporter
            .into_diagnostics()
            .iter()
            .map(|record| {
                assert_eq!(record.detail(), Some(detail::value_preformatted()));
                assert_eq!(record.severity(), Severity::Warning);
                let Location::Region(region) = record.location() else {
                    panic!("the warning points into the unit");
                };
                let range = region.range().start() as usize..region.range().end() as usize;
                (
                    record.parameter().expect("a parameter").to_owned(),
                    text[range].to_owned(),
                )
            })
            .collect()
    }

    fn warned(body: &str) -> Vec<(String, String)> {
        warned_with(body, &[])
    }

    /// Whether giving `value` to a message as `$v`, after `before`, is warned
    /// about, at the value.
    fn gives(before: &str, value: &str) -> bool {
        let found = warned(&format!("{before}\nintent('{{$v}}', {{ v: {value} }})\n"));
        match found.as_slice() {
            [] => false,
            [(name, text)] => {
                assert_eq!((name.as_str(), text.as_str()), ("v", value));
                true
            }
            more => panic!("one value gives one warning: {more:?}"),
        }
    }

    #[test]
    fn what_each_method_that_formats_gives_is_warned_about() {
        for value in [
            "date.toLocaleDateString()",
            "date.toLocaleTimeString('en-US')",
            "total.toLocaleString()",
            "date.toDateString()",
            "date.toTimeString()",
            "date.toUTCString()",
            "total.toFixed(2)",
            "total.toPrecision(3)",
            "new Intl.NumberFormat('en-US').format(total)",
            "range.formatRange(from, to)",
            "money.formatToParts(total).map((part) => part.value).join('')",
            "range.formatRangeToParts(from, to).map(text).join('')",
            "total['toFixed'](2)",
            "total?.toFixed(2)",
            "total.toFixed?.(2)",
        ] {
            assert!(gives("", value), "{value}");
        }
    }

    #[test]
    fn another_method_or_a_plain_value_is_not() {
        for value in [
            "total",
            "date",
            "'Pro'",
            "name.trim()",
            "names.join(', ')",
            "date.toISOString()",
            "date.getFullYear()",
            "total[format](2)",
            "format",
            "total.toFixed",
        ] {
            assert!(!gives("", value), "{value}");
        }
    }

    #[test]
    fn a_formatted_string_stays_one_in_an_expression_that_makes_text_of_it() {
        for value in [
            "(total.toFixed(2))",
            "total.toFixed(2) as string",
            "total.toFixed(2)!",
            "'$' + total.toFixed(2)",
            "total.toFixed(2) + ' USD'",
            "`$${total.toFixed(2)}`",
            "total > 0 ? total.toFixed(2) : 'free'",
            "total > 0 ? 'paid' : total.toFixed(2)",
            "total.toFixed(2) || 'free'",
            "label ?? total.toFixed(2)",
            "(count(), total.toFixed(2))",
            "(last = total.toFixed(2))",
            "await total.toFixed(2)",
            "total.toFixed(2).replace('.', ',')",
            "total.toFixed(2).replace('.', ',').padStart(8)",
            // Or in what is made of what it is given.
            "'{n}'.replace('{n}', total.toFixed(2))",
            "'$'.concat(total.toFixed(2))",
            "[low.toFixed(2), high.toFixed(2)].join(' to ')",
            "[...parts, total.toFixed(2)].join(' ')",
            "[...[total.toFixed(2)]].join(' ')",
            "[total.toFixed(2)][0]",
            "[total.toFixed(2)]?.[0]",
        ] {
            assert!(gives("", value), "{value}");
        }
    }

    #[test]
    fn what_a_formatted_string_is_only_read_for_is_not_one() {
        for value in [
            "Number(total.toFixed(2))",
            "+total.toFixed(2)",
            "total.toFixed(2) === '0.00'",
            "total.toFixed(2) ? 'paid' : 'free'",
            "total.toFixed(2).length",
            "total.toFixed(2).includes('.')",
            "round(total.toFixed(2))",
            "() => total.toFixed(2)",
            "function () { return total.toFixed(2) }",
            "(total.toFixed(2), total)",
            "total.toFixed(2) - 1",
            "names.slice(total.toFixed(0))",
            "new Total(total.toFixed(2))",
            "{ shown: total.toFixed(2) }",
        ] {
            assert!(!gives("", value), "{value}");
        }
    }

    #[test]
    fn a_value_no_intent_keeps_is_not_warned_about() {
        assert!(!gives("", "noIntent(version.toFixed(1), 'A version')"));
        assert!(!gives(
            "const shown = noIntent(version.toFixed(1), 'A version')",
            "shown"
        ));
    }

    #[test]
    fn a_variable_that_is_given_a_formatted_string_is_followed() {
        for before in [
            "const shown = total.toFixed(2)",
            "const text = total.toFixed(2)\nconst shown = `$${text}`",
            "const text = total.toFixed(2)\nconst shown = text",
            "const text = total.toFixed(2)\nconst shown = paid ? text : 'free'",
            // In whichever order the names are declared.
            "function f() { return later }\nconst shown = f()\nconst later = total.toFixed(2)",
            "let shown = total.toFixed(2)",
            "var shown = total.toFixed(2)",
            "let shown\nif (total) shown = total.toFixed(2)",
            "let shown = '$'\nshown += total.toFixed(2)",
            "let shown = ''\nshown ||= total.toFixed(2)",
            "let shown\nshown ??= total.toFixed(2)",
            "const [shown] = [total.toFixed(2)]",
            "const [, shown = ''] = totals.map((n) => n.toFixed(2))",
        ] {
            assert!(gives(before, "shown"), "{before}");
        }
        for before in [
            "const shown = total",
            "let shown = 0\nshown -= total.toFixed(2)",
            "let shown = 0\nshown = Number(total.toFixed(2))",
            "function show(shown) {}\nshow(total.toFixed(2))",
        ] {
            assert!(!gives(before, "shown"), "{before}");
        }
    }

    #[test]
    fn a_list_of_formatted_strings_is_followed() {
        for (before, value) in [
            ("", "totals.map((n) => n.toFixed(2)).join(', ')"),
            (
                "",
                "totals.map(function (n) { return n.toFixed(2) }).join()",
            ),
            ("", "totals.map(usd.format).join(', ')"),
            ("", "totals.flatMap((n) => [n.toFixed(2), '+']).join(' ')"),
            ("", "totals.reduce((text, n) => text + n.toFixed(2), '')"),
            (
                "",
                "totals.reduceRight((text, n) => text + n.toFixed(2), '')",
            ),
            ("", "await load().then((n) => n.toFixed(2))"),
            (
                "const price = (n) => n.toFixed(2)",
                "totals.map(price).join(', ')",
            ),
            (
                "const shown = totals.map((n) => n.toFixed(2))",
                "shown.join(', ')",
            ),
            ("const shown = totals.map((n) => n.toFixed(2))", "shown[0]"),
            (
                "const shown = []\nfor (const n of totals) shown.push(n.toFixed(2))",
                "shown.join(', ')",
            ),
            (
                "const shown = ['a']\nshown.unshift('b', total.toFixed(2))",
                "shown.join(', ')",
            ),
        ] {
            assert!(gives(before, value), "{before} {value}");
        }
        for (before, value) in [
            ("", "totals.map((n) => n + 1).join(', ')"),
            ("", "totals.forEach((n) => n.toFixed(2))"),
            ("", "totals.map(names, (n) => n.toFixed(2)).join(', ')"),
            (
                "const shown = []\nshown.fill(total.toFixed(2))",
                "shown.join(', ')",
            ),
        ] {
            assert!(!gives(before, value), "{before} {value}");
        }
    }

    #[test]
    fn an_element_a_loop_reads_is_followed() {
        assert_eq!(
            warned(
                "for (const shown of totals.map((n) => n.toFixed(2))) list.push(intent('{$v}', { v: shown }))\nfor (const n of totals) list.push(intent('{$v}', { v: n }))\n"
            ),
            [("v".to_owned(), "shown".to_owned())]
        );
    }

    #[test]
    fn a_member_that_gives_a_formatted_string_is_followed() {
        for (before, value) in [
            ("const row = { shown: total.toFixed(2) }", "row.shown"),
            ("const row = { shown: total.toFixed(2) }", "row['shown']"),
            ("const row = { shown: total.toFixed(2) }", "row?.shown"),
            ("const row = { 'shown': total.toFixed(2) }", "row.shown"),
            (
                "const row = { get shown() { return total.toFixed(2) } }",
                "row.shown",
            ),
            ("const row = {}\nrow.shown = total.toFixed(2)", "row.shown"),
            (
                "const fmt = { price: (n) => n.toFixed(2) }",
                "fmt.price(total)",
            ),
            (
                "const fmt = { price(n) { return n.toFixed(2) } }",
                "fmt.price(total)",
            ),
            (
                "const fmt = { price: (n) => n.toFixed(2) }\nconst all = { ...fmt }",
                "all.price(total)",
            ),
            (
                "const fmt = { price: (n) => n.toFixed(2) }\nconst f = fmt",
                "f.price(total)",
            ),
            (
                "const fmt = en ? { price: (n) => n.toFixed(2) } : { price: other }",
                "fmt.price(total)",
            ),
            (
                "class Fmt { static price(n) { return n.toFixed(2) } }",
                "Fmt.price(total)",
            ),
            (
                "class Fmt { static price = (n) => n.toFixed(2) }",
                "Fmt.price(total)",
            ),
            (
                "class Fmt { static get zero() { return (0).toFixed(2) } }",
                "Fmt.zero",
            ),
            (
                "const Fmt = class { static price(n) { return n.toFixed(2) } }",
                "Fmt.price(total)",
            ),
            (
                "const fmt = { price: (n) => n.toFixed(2) }\nconst { price } = fmt",
                "price(total)",
            ),
            (
                "const fmt = { price: (n) => n.toFixed(2) }\nconst { price } = en ? fmt : other",
                "price(total)",
            ),
            (
                "const row = { shown: total.toFixed(2) }\nconst { shown: text } = row",
                "text",
            ),
            ("const { shown = total.toFixed(2) } = row", "shown"),
        ] {
            assert!(gives(before, value), "{before} {value}");
        }
    }

    #[test]
    fn a_member_of_something_else_is_not_followed() {
        for (before, value) in [
            ("const row = { shown: total.toFixed(2) }", "row"),
            ("const row = { shown: total.toFixed(2) }", "row.total"),
            ("const row = { shown: total.toFixed(2) }", "other.shown"),
            ("const row = { [shown]: total.toFixed(2) }", "row.shown"),
            (
                "const row = { set shown(n) { return n.toFixed(2) } }",
                "row.shown",
            ),
            (
                "const row = { a: { shown: total.toFixed(2) } }",
                "row.a.shown",
            ),
            ("const fmt = { price: (n) => n.toFixed(2) }", "fmt.price"),
            (
                "class Fmt { price(n) { return n.toFixed(2) } }",
                "Fmt.price(total)",
            ),
            (
                "class Fmt { static set price(n) { return n.toFixed(2) } }",
                "Fmt.price",
            ),
            (
                "function fmt() { return { price: (n) => n.toFixed(2) } }",
                "fmt().price(total)",
            ),
            ("const { shown } = { shown: total.toFixed(2) }", "shown"),
            (
                "const row = { shown: total.toFixed(2) }\nconst { total: text } = row",
                "text",
            ),
        ] {
            assert!(!gives(before, value), "{before} {value}");
        }
    }

    #[test]
    fn a_method_that_formats_is_followed_when_it_is_taken_from_what_has_it() {
        for before in [
            "const { format } = new Intl.NumberFormat('en-US')",
            "const { format = String } = formatter",
            "const { format: usd } = new Intl.NumberFormat('en-US')\nconst format = usd",
            "const format = new Intl.NumberFormat('en-US').format",
            "const usd = new Intl.NumberFormat('en-US')\nconst format = usd.format.bind(usd)",
            "let format\nformat = usd.format",
        ] {
            assert!(gives(before, "format(total)"), "{before}");
            assert!(!gives(before, "format"), "{before}");
        }
        assert!(!gives("const { price: format } = shop", "format(total)"));
    }

    #[test]
    fn a_function_some_return_of_which_is_formatted_is_followed() {
        for before in [
            "function price(n) { return n.toFixed(2) }",
            "function price(n) { if (n === 0) return 'free'\nreturn n.toFixed(2) }",
            "function price(n) { const text = n.toFixed(2)\nreturn text }",
            "const price = (n) => n.toFixed(2)",
            "const price = (n) => { return n.toFixed(2) }",
            "const price = function (n) { return n.toFixed(2) }",
            "function cents(n) { return n.toFixed(2) }\nfunction price(n) { return cents(n) }",
            "function cents(n) { return n.toFixed(2) }\nconst price = cents",
            "const price = en ? (n) => n.toFixed(2) : String",
            "const price = (n) => { switch (n) { case 0: return 'free'; default: { return n.toFixed(2) } } }",
            // One that is made by another.
            "const money = (digits) => (n) => n.toFixed(digits)\nconst price = money(2)",
            "function money(digits) { return function (n) { return n.toFixed(digits) } }\nconst price = money(2)",
            "function money(digits) { const usd = (n) => n.toFixed(digits)\nreturn usd }\nconst price = money(2)",
        ] {
            assert!(gives(before, "price(total)"), "{before}");
        }
        assert!(gives(
            "const money = (digits) => (n) => n.toFixed(digits)",
            "money(2)(total)"
        ));
        assert!(gives("", "((n) => n.toFixed(2))(total)"));
        assert!(gives(
            "async function price(n) { return n.toFixed(2) }",
            "await price(total)"
        ));
    }

    #[test]
    fn a_function_that_returns_no_formatted_string_is_not() {
        for before in [
            "function price(n) { n.toFixed(2)\nreturn n }",
            "function price(n) { const inner = () => n.toFixed(2)\nreturn n }",
            "function price(n) { const inner = () => { return n.toFixed(2) }\nreturn n }",
            "function price(n) { function inner() { return n.toFixed(2) }\nreturn n }",
            "function price(n) { class Inner { text() { return n.toFixed(2) } }\nreturn n }",
            "function price(n) { return }",
            "function* price(n) { return n.toFixed(2) }",
            "const price = (n) => n",
            "const price = (digits) => (n) => n.toFixed(digits)",
            "const price = (a) => (b) => (n) => n.toFixed(a + b)\nconst other = price(1)(2)",
            "const price = (n) => { n.toFixed(2)\nreturn n }",
        ] {
            assert!(!gives(before, "price(total)"), "{before}");
        }
    }

    #[test]
    fn a_name_gives_what_it_holds_only_as_it_is_used() {
        // A function is no string, and a string is not called.
        assert!(!gives("function price(n) { return n.toFixed(2) }", "price"));
        assert!(!gives("const shown = total.toFixed(2)", "shown()"));
        let first = "const shown = totals.map((n) => n.toFixed(2))\nconst first = shown[0]";
        assert!(gives(first, "first"));
        assert!(!gives(first, "first()"));
        // What a method of a function gives is not what the function does.
        let price = "const price = (n) => n.toFixed(2)";
        assert!(!gives(price, "price.once()(total)"));
    }

    #[test]
    fn names_that_lead_to_each_other_end() {
        assert!(!gives(
            "function a(n) { return b(n) }\nfunction b(n) { return a(n) }",
            "a(1)"
        ));
        assert!(gives(
            "function a(n) { return n > 1 ? b(n) : n.toFixed(2) }\nfunction b(n) { return a(n - 1) }",
            "b(1)"
        ));
    }

    #[test]
    fn an_imported_name_gives_what_its_unit_says() {
        let body = "import { price, unit } from './format'\nintent('{$a} {$b} {$c}', { a: price(1), b: unit, c: `${unit}` })\n";
        assert_eq!(warned(body), []);
        assert_eq!(
            warned_with(body, &[("price", way(None, 1)), ("unit", way(None, 0))]),
            [
                ("a".to_owned(), "price(1)".to_owned()),
                ("b".to_owned(), "unit".to_owned()),
                ("c".to_owned(), "`${unit}`".to_owned()),
            ]
        );
    }

    #[test]
    fn a_member_of_an_imported_name_gives_what_its_unit_says() {
        let body = "import * as fmt from './format'\nconst { price } = fmt\nintent('{$a} {$b} {$c}', { a: fmt.price(1), b: fmt.unit, c: price(2) })\n";
        assert_eq!(warned(body), []);
        assert_eq!(
            warned_with(body, &[("fmt", way(Some("price"), 1))]),
            [
                ("a".to_owned(), "fmt.price(1)".to_owned()),
                ("c".to_owned(), "price(2)".to_owned()),
            ]
        );
    }

    /// The ways each name of `body` gives a formatted string, by the name,
    /// `default` for what it exports so without one: a member or itself, and
    /// how many times it is called.
    fn ways(body: &str) -> Vec<(String, Option<String>, u8)> {
        let arena = Allocator::default();
        let parsed = parse(&arena, body, Grammar::TsModule);
        let scoping = parsed.semantic.scoping();
        let formats = Formats::of(parsed.program, scoping, BTreeMap::new());
        let named = scoping
            .symbol_ids()
            .map(|symbol| (scoping.symbol_name(symbol), Holder::Binding(symbol)))
            .chain([("default", Holder::Default)]);
        named
            .filter_map(|(name, holder)| Some((name, formats.get(holder)?)))
            .flat_map(|(name, ways)| {
                ways.iter()
                    .map(|way| (name.to_owned(), way.member.clone(), way.calls))
            })
            .collect()
    }

    #[test]
    fn what_a_unit_exports_by_default_without_a_name_is_one_it_has() {
        for (body, member, calls) in [
            ("export default (n) => n.toFixed(2)", None, 1),
            (
                "export default function (n) { return n.toFixed(2) }",
                None,
                1,
            ),
            ("export default (0).toFixed(2)", None, 0),
            (
                "export default { price: (n) => n.toFixed(2) }",
                Some("price"),
                1,
            ),
            (
                "export default class { static price(n) { return n.toFixed(2) } }",
                Some("price"),
                1,
            ),
        ] {
            assert_eq!(
                ways(body),
                [("default".to_owned(), member.map(str::to_owned), calls)],
                "{body}"
            );
        }
        // One with a name has it by that name.
        assert_eq!(
            ways("export default function price(n) { return n.toFixed(2) }"),
            [("price".to_owned(), None, 1)]
        );
        assert_eq!(ways("export default interface Price {}"), []);
        // One that is no declaration is what holds it.
        assert_eq!(
            ways("const Fmt = class { static price(n) { return n.toFixed(2) } }"),
            [("Fmt".to_owned(), Some("price".to_owned()), 1)]
        );
    }

    #[test]
    fn a_namespace_has_the_members_a_unit_exports_and_not_theirs() {
        let exports = BTreeMap::from([
            ("price", Ways::from([way(None, 1), way(None, 0)])),
            ("fmt", Ways::from([way(Some("price"), 1)])),
        ]);
        assert_eq!(
            ways_of_members(exports.iter().map(|(name, ways)| (*name, ways))),
            Ways::from([way(Some("price"), 0), way(Some("price"), 1)])
        );
    }

    #[test]
    fn names_that_pass_on_many_members_end() {
        // Each of two thousand names has each of two thousand members.
        let members: Vec<String> = (0..2000).map(|n| format!("m{n}: n.toFixed(2)")).collect();
        let names: Vec<String> = (1..2000)
            .map(|n| format!("const a{n} = a{}", n - 1))
            .collect();
        let body = format!(
            "const a0 = {{ {} }}\n{}",
            members.join(", "),
            names.join("\n")
        );
        let started = std::time::Instant::now();
        assert_eq!(ways(&body).len(), MOST_WAYS);
        assert!(started.elapsed() < std::time::Duration::from_secs(20));
    }

    #[test]
    fn each_value_of_each_use_is_warned_about_by_its_name() {
        assert_eq!(
            warned(
                "const date = day.toLocaleDateString()\nintent('{$date} {$total} {$name}', { date, 'total': n.toFixed(2), name })\nintent(mf2`{$date}`, { date })\n"
            ),
            [
                ("date".to_owned(), "date".to_owned()),
                ("total".to_owned(), "n.toFixed(2)".to_owned()),
                ("date".to_owned(), "date".to_owned()),
            ]
        );
    }

    #[test]
    fn a_use_is_found_wherever_it_is_written() {
        for (before, after) in [
            ("", ""),
            ("const text = ", ""),
            ("title.textContent = ", ""),
            ("const render = () => ", ""),
            ("export const page = { title: () => ", " }"),
            ("class Page { title = ", " }"),
            ("function render() { return ", " }"),
            ("if (open) for (const n of all) list.push(", ")"),
        ] {
            let body = format!("{before}intent('{{$n}}', {{ n: n.toFixed(2) }}){after}\n");
            assert_eq!(
                warned(&body),
                [("n".to_owned(), "n.toFixed(2)".to_owned())],
                "{body}"
            );
        }
    }

    #[test]
    fn the_values_of_a_use_that_assembles_nodes_are_its_third_argument() {
        assert_eq!(
            warned(
                "intentNodes('{#b}{$n}{/b}', { b: () => tag(n.toFixed(1)) }, { n: n.toFixed(2) })\n"
            ),
            [("n".to_owned(), "n.toFixed(2)".to_owned())]
        );
    }

    #[test]
    fn a_call_of_another_function_gives_no_message_a_value() {
        assert_eq!(
            warned("format('{$n}', { n: n.toFixed(2) })\nnoIntent('x', { n: n.toFixed(2) })\n"),
            []
        );
    }

    #[test]
    fn a_parameter_object_that_cannot_be_read_whole_is_read_as_far_as_it_can() {
        assert_eq!(
            warned("intent('{$a}', { ...rest, [key]: 1..toFixed(1), a: n.toFixed(2) })\nintent('{$a}', values)\n"),
            [("a".to_owned(), "n.toFixed(2)".to_owned())]
        );
    }

    #[test]
    fn a_long_concatenation_is_read_to_its_start() {
        let value = format!("n.toFixed(2){}", " + ''".repeat(400));
        assert!(gives("", &value));
    }

    #[test]
    fn the_walk_stops_when_it_is_cancelled() {
        let text = format!(
            "{NODES_PRELUDE}{}",
            "intent('{$n}', { n: n.toFixed(2) })\n".repeat(400)
        );
        let arena = Allocator::default();
        let parsed = parse(&arena, &text, Grammar::TsModule);
        let mut reporter = reporter(&text);
        let intrinsics =
            binding::scan(parsed.program, nodes_profile().binding_set(), &mut reporter).unwrap();
        assert_eq!(
            warn(
                &parsed,
                &intrinsics,
                &BTreeMap::new(),
                &mut reporter,
                &|| true
            ),
            Err(ProducerFailure::Cancelled)
        );
        assert!(reporter.into_diagnostics().is_empty());
    }
}
