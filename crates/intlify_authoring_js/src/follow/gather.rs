// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! Reading what a unit says of its values from its tree.
//!
//! The values that may be followed are: a call of `intent()` or
//! `noIntent()`; a read of a name; a read of a property by a static name; a
//! direct call of a name; a conditional expression; and an object literal
//! that gives each of its properties a value under a static name. A function
//! may be, where it is neither async nor a generator and gives such a value
//! each time it returns. Anything else, a method call, a computed property, an
//! array element, is not followed: the facts have nothing of it, nor of what
//! is made of it.
//!
//! A name is given a value where a `const` is declared, or a function. What is
//! written to the name of a function later is not read. Any other name, of a
//! parameter, a `let` or a `var`, is one that is given nothing.

use std::borrow::Cow;
use std::iter::once;

use oxc_ast::ast::{
    ArrowFunctionExpression, BinaryExpression, BindingPattern, CallExpression, Expression,
    Function, IdentifierReference, ObjectExpression, ObjectPropertyKind, PropertyKind,
    ReturnStatement, Statement, VariableDeclarationKind, VariableDeclarator,
};
use oxc_ast_visit::{walk, Visit};
use oxc_semantic::{ScopeFlags, Scoping, SymbolId};
use oxc_span::{GetSpan, Span};

use super::facts::{Facts, Is, NameId, Value, ValueId};
use crate::binding::{Intrinsic, IntrinsicSymbols};
use crate::parse::Parsed;
use crate::syntax::transparent;

/// What the unit `parsed`, which binds `intrinsics`, says of its values.
pub(crate) fn facts(parsed: &Parsed<'_>, intrinsics: &IntrinsicSymbols) -> Facts {
    let scoping = parsed.semantic.scoping();
    let mut gatherer = Gatherer {
        scoping,
        intrinsics,
        facts: Facts::default(),
        names: vec![None; scoping.symbols_len()],
        returned: Vec::new(),
    };
    gatherer.visit_program(parsed.program);
    for symbol in scoping.iter_bindings_in(scoping.root_scope_id()) {
        let name = gatherer.name(symbol);
        let spelled = scoping.symbol_name(symbol).to_owned();
        gatherer.facts.top.insert(spelled, name);
    }
    gatherer.facts
}

/// Walks a unit for its values. Each expression is read once, whatever it is
/// in, by [`value`](Self::value).
struct Gatherer<'g> {
    scoping: &'g Scoping,
    intrinsics: &'g IntrinsicSymbols,
    facts: Facts,
    /// The place of each symbol among the names, for those met so far.
    names: Vec<Option<NameId>>,
    /// What each function around the place that is read gives where it
    /// returns, the innermost last, with none for what is not followed.
    returned: Vec<Vec<Option<ValueId>>>,
}

impl Gatherer<'_> {
    /// Read `expression`, and what is in it, and give its value, if that may
    /// be followed.
    fn value(&mut self, expression: &Expression<'_>) -> Option<ValueId> {
        let expression = transparent(expression);
        let is = match expression {
            Expression::Identifier(identifier) => {
                let symbol = value_symbol(identifier, self.scoping)?;
                Is::Name(self.name(symbol))
            }
            Expression::CallExpression(call) => self.call(call)?,
            Expression::StaticMemberExpression(member) => {
                let of = self.value(&member.object)?;
                let name = member.property.name.to_string();
                (!member.optional).then_some(Is::Member { of, name })?
            }
            Expression::ConditionalExpression(conditional) => {
                self.visit_expression(&conditional.test);
                let one = self.value(&conditional.consequent);
                let other = self.value(&conditional.alternate);
                Is::Either([one?, other?])
            }
            Expression::ObjectExpression(object) => self.object(object)?,
            Expression::FunctionExpression(function) => {
                self.function(function, ScopeFlags::Function)?
            }
            Expression::ArrowFunctionExpression(arrow) => self.arrow(arrow)?,
            Expression::BinaryExpression(binary) => {
                self.sides(binary);
                return None;
            }
            _ => {
                walk::walk_expression(self, expression);
                return None;
            }
        };
        Some(self.add(expression.span(), is))
    }

    /// Read both sides of `binary`. What adds up many parts is one in the left
    /// of another: they are read one after another, not each in the one around
    /// it.
    fn sides(&mut self, binary: &BinaryExpression<'_>) {
        let mut rights = vec![&binary.right];
        let mut left = &binary.left;
        while let Expression::BinaryExpression(binary) = left {
            rights.push(&binary.right);
            left = &binary.left;
        }
        for side in once(left).chain(rights.into_iter().rev()) {
            self.value(side);
        }
    }

    /// Read a call. It is followed where it calls a name directly.
    fn call(&mut self, call: &CallExpression<'_>) -> Option<Is> {
        self.visit_expression(&call.callee);
        self.visit_arguments(&call.arguments);
        let Expression::Identifier(callee) = transparent(&call.callee) else {
            return None;
        };
        let symbol = value_symbol(callee, self.scoping).filter(|_| !call.optional)?;
        match self.intrinsics.get(symbol) {
            Some(Intrinsic::Intent | Intrinsic::NoIntent) => Some(Is::Decided),
            Some(_) => None,
            None => Some(Is::Call(self.name(symbol))),
        }
    }

    /// Read an object literal. It is followed where each of its properties is
    /// a value that may be, under a static name.
    fn object(&mut self, object: &ObjectExpression<'_>) -> Option<Is> {
        let mut members = Some(Vec::with_capacity(object.properties.len()));
        for property in &object.properties {
            let member = match property {
                ObjectPropertyKind::ObjectProperty(property) => {
                    self.visit_property_key(&property.key);
                    let value = self.value(&property.value);
                    let is_plain = !property.computed && property.kind == PropertyKind::Init;
                    let name = property.key.static_name().filter(|_| is_plain);
                    name.map(Cow::into_owned).zip(value)
                }
                ObjectPropertyKind::SpreadProperty(spread) => {
                    self.visit_expression(&spread.argument);
                    None
                }
            };
            if let (Some(all), Some(member)) = (&mut members, member) {
                all.push(member);
            } else {
                members = None;
            }
        }
        members.map(Is::Object)
    }

    /// Read a function. It is followed where it is neither async nor a
    /// generator.
    fn function(&mut self, function: &Function<'_>, flags: ScopeFlags) -> Option<Is> {
        self.returned.push(Vec::new());
        walk::walk_function(self, function, flags);
        let returned = self.returned.pop()?;
        let gives_at_once = !function.r#async && !function.generator;
        given_each_time(returned).filter(|_| gives_at_once)
    }

    /// Read an arrow function, as [`function`](Self::function) reads one.
    fn arrow(&mut self, arrow: &ArrowFunctionExpression<'_>) -> Option<Is> {
        self.returned.push(Vec::new());
        match arrow.body.statements.first() {
            Some(Statement::ExpressionStatement(statement)) if arrow.expression => {
                self.visit_formal_parameters(&arrow.params);
                self.gives(Some(&statement.expression));
            }
            _ => walk::walk_arrow_function_expression(self, arrow),
        }
        let returned = self.returned.pop()?;
        given_each_time(returned).filter(|_| !arrow.r#async)
    }

    /// Note that the innermost function gives `returned`, or nothing, where
    /// it returns.
    fn gives(&mut self, returned: Option<&Expression<'_>>) {
        let value = returned.and_then(|returned| self.value(returned));
        if let Some(function) = self.returned.last_mut() {
            function.push(value);
        }
    }

    /// Note that the binding `symbol` is given `value`, if that is followed.
    fn give(&mut self, symbol: Option<SymbolId>, value: Option<ValueId>) {
        if let (Some(symbol), Some(value)) = (symbol, value) {
            let name = self.name(symbol);
            self.facts.given.push((name, value));
        }
    }

    fn add(&mut self, at: Span, is: Is) -> ValueId {
        let value = ValueId(place(self.facts.values.len()));
        let at = (at.start, at.end);
        self.facts.values.push(Value { at, is });
        value
    }

    fn name(&mut self, symbol: SymbolId) -> NameId {
        *self.names[symbol.index()].get_or_insert_with(|| {
            let name = NameId(place(self.facts.names.len()));
            self.facts
                .names
                .push(self.scoping.symbol_span(symbol).start);
            name
        })
    }
}

/// The binding whose value `identifier` reads, if it reads one.
pub(super) fn value_symbol(
    identifier: &IdentifierReference<'_>,
    scoping: &Scoping,
) -> Option<SymbolId> {
    let reference = scoping.get_reference(identifier.reference_id.get()?);
    reference.symbol_id().filter(|_| reference.is_value())
}

/// The function that gives `returned` where it returns, unless it never does,
/// or something of that is not followed.
fn given_each_time(returned: Vec<Option<ValueId>>) -> Option<Is> {
    let returned: Vec<ValueId> = returned.into_iter().collect::<Option<_>>()?;
    (!returned.is_empty()).then_some(Is::Function(returned))
}

/// The place of what is added to a list of `len`. A unit has fewer bytes than
/// there are places.
fn place(len: usize) -> u32 {
    u32::try_from(len).expect("a unit has fewer values than bytes, which are counted in 32 bits")
}

impl<'a> Visit<'a> for Gatherer<'_> {
    fn visit_expression(&mut self, expression: &Expression<'a>) {
        self.value(expression);
    }

    fn visit_variable_declarator(&mut self, declarator: &VariableDeclarator<'a>) {
        self.visit_binding_pattern(&declarator.id);
        let Some(init) = &declarator.init else {
            return;
        };
        let value = self.value(init);
        if let BindingPattern::BindingIdentifier(binding) = &declarator.id {
            if declarator.kind == VariableDeclarationKind::Const {
                self.give(binding.symbol_id.get(), value);
            }
        }
    }

    /// Reads a declaration, which gives its name the function, or a method of
    /// a class. A function expression is a value.
    fn visit_function(&mut self, function: &Function<'a>, flags: ScopeFlags) {
        let is = self.function(function, flags);
        let value = is.map(|is| self.add(function.span, is));
        let name = function.id.as_ref();
        self.give(name.and_then(|name| name.symbol_id.get()), value);
    }

    fn visit_return_statement(&mut self, statement: &ReturnStatement<'a>) {
        self.gives(statement.argument.as_ref());
    }
}
