// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! Where a unit could change the text of a table.
//!
//! A table is an object literal of traced values that a `const` holds, and a
//! sink reads its text as it is declared. Code that writes a member of a
//! table that holds text, by assignment, `delete`, an update, or
//! `Object.assign()`, could put any text there, so it is found. So is code
//! that puts such a table in another object, by assignment or with
//! `Object.assign()`: a write through that object would change the table where
//! nothing here sees it. A table that holds no text has none to lose, so what
//! is done with it is left alone.
//!
//! Which table an expression gives is read from the names that hold one, the
//! members of those, the objects and arrays the expression makes, and what
//! passes a value on, such as a conditional. What a call gives is not
//! followed, but for `Object.assign()`, which gives the object it fills. What
//! an object, an array, a call or an assignment gives is kept until the
//! statement it is in ends, so that one in another does not double the work.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use oxc_ast::ast::{
    Argument, ArrayExpression, ArrayExpressionElement, AssignmentExpression, AssignmentTarget,
    AssignmentTargetMaybeDefault, AssignmentTargetProperty, CallExpression, ChainElement,
    Expression, ForInStatement, ForOfStatement, LogicalOperator, MemberExpression,
    ObjectExpression, ObjectPropertyKind, Program, SimpleAssignmentTarget, Statement,
    UnaryExpression, UnaryOperator, UpdateExpression,
};
use oxc_ast_visit::{walk, Visit};
use oxc_semantic::{IsGlobalReference, Scoping};
use oxc_span::{GetSpan, Span};

use super::survey::{key, Key};
use super::traced::{Traced, Traces};
use crate::syntax::{sets_prototype, static_string, transparent};

/// What a unit does with a table that holds text that may change the text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum TableUse {
    /// It writes a member of the table, or fills the table with
    /// `Object.assign()`.
    Written,
    /// It puts the table in another object, through which a write is not
    /// found.
    Stored,
}

/// What `program`, whose bindings hold what `traces` says, does with the
/// tables that hold text that may change the text, in source order: where a
/// member it writes is, or the call that fills the table, and where a table it
/// puts in another object is given.
///
/// A value written at one of `shown`, or in parentheses or an assertion there,
/// is made text, so it puts no table anywhere.
pub(super) fn table_uses(
    program: &Program<'_>,
    scoping: &Scoping,
    traces: &Traces,
    shown: &BTreeSet<Key>,
) -> BTreeSet<(Span, TableUse)> {
    let mut uses = Uses {
        values: Values {
            scoping,
            traces,
            kept: BTreeMap::new(),
        },
        shown,
        found: BTreeSet::new(),
    };
    if traces.any_table_holds_text() {
        uses.visit_program(program);
    }
    uses.found
}

/// The tables that hold text that an expression may give, and those in the
/// objects and the arrays it makes. Where it may give one of several values,
/// as a conditional does, these are the tables of each.
#[derive(Debug, Clone, Default)]
struct Given<'t> {
    /// The tables it may give, as they are declared, and where it gives each.
    tables: Vec<(&'t Traced, Span)>,
    /// What is in the object it may make, if a table is.
    made: Option<Rc<Members<'t>>>,
}

impl<'t> Given<'t> {
    fn is_empty(&self) -> bool {
        self.tables.is_empty() && self.made.is_none()
    }

    /// Add `held`, given at `place`, if it is a table that holds text.
    fn add_table(&mut self, held: &'t Traced, place: Span) {
        if held.holds_text() {
            self.tables.push((held, place));
        }
    }

    fn add(&mut self, other: Self) {
        self.tables.extend(other.tables);
        match (&mut self.made, other.made) {
            (Some(made), Some(other)) => Rc::make_mut(made).add(&other),
            (made @ None, other) => *made = other,
            (Some(_), None) => {}
        }
    }

    /// The same, with each table it may give itself given at `place`.
    fn at(mut self, place: Span) -> Self {
        for (_, given_at) in &mut self.tables {
            *given_at = place;
        }
        self
    }

    /// What its member `name` may give, or what any member of it may where
    /// the name is known only when the code runs.
    ///
    /// An object gives the members of its prototype like its own. No name
    /// gives both the prototype and what is in it, which would double the work
    /// with each object in another: one that is known only when the code runs
    /// is not taken for that of the prototype, and `__proto__` is not looked
    /// for in the prototype.
    fn member(&self, name: Option<&str>) -> Self {
        let mut given = Self::default();
        for (table, place) in &self.tables {
            match name {
                Some(name) => {
                    if let Some(held) = table.member(name) {
                        given.add_table(held, *place);
                    }
                }
                None => {
                    for (_, held) in table.members() {
                        given.add_table(held, *place);
                    }
                }
            }
        }
        if let Some(made) = &self.made {
            match name {
                Some(name) => given.add(made.named.get(name).cloned().unwrap_or_default()),
                None => made.named.values().for_each(|held| given.add(held.clone())),
            }
            given.add(made.unnamed.clone());
            if name.is_none_or(is_index) {
                given.add(made.elements.clone());
            }
            given.add(match name {
                Some("__proto__") => made.prototype.clone(),
                name => made.prototype.member(name),
            });
        }
        given
    }

    /// Call `found` with the place of each of the tables.
    fn each(&self, found: &mut dyn FnMut(Span)) {
        for (_, place) in &self.tables {
            found(*place);
        }
        if let Some(made) = &self.made {
            let others = [&made.unnamed, &made.elements, &made.prototype];
            for held in made.named.values().chain(others) {
                held.each(found);
            }
        }
    }
}

/// What the members of an object and its prototype may give, for those that
/// may give a table.
#[derive(Debug, Clone, Default)]
struct Members<'t> {
    /// Those of a known name.
    named: BTreeMap<String, Given<'t>>,
    /// Those whose name is known only when the code runs.
    unnamed: Given<'t>,
    /// The elements of an array whose index is known only when the code runs.
    elements: Given<'t>,
    /// The prototype. A member of the object's own that is named `__proto__`, as
    /// in `{ ['__proto__']: value }`, is one of `named`.
    prototype: Given<'t>,
}

impl<'t> Members<'t> {
    /// Give the member `name` what `given` says, in the place of what the
    /// name had before.
    fn set(&mut self, name: Option<&str>, given: Given<'t>) {
        match name {
            Some(name) if given.is_empty() => {
                self.named.remove(name);
            }
            Some(name) => {
                self.named.insert(name.to_owned(), given);
            }
            None => self.unnamed.add(given),
        }
    }

    /// Add the members of what `given` says, each of which may be there or
    /// not. The prototype of an object is not copied with its members.
    ///
    /// None takes the place of an earlier one, although a table declares what
    /// it has: the table may have lost it by then in a way that is not
    /// followed, and `Object.assign(own, table, own)` reads `own` once more
    /// after it has written it.
    fn copy(&mut self, given: &Given<'t>) {
        for (table, place) in &given.tables {
            for (name, held) in table.members().filter(|(_, held)| held.holds_text()) {
                let member = self.named.entry(name.to_owned()).or_default();
                member.tables.push((held, *place));
            }
        }
        if let Some(made) = &given.made {
            self.add_own(made);
        }
    }

    fn add_own(&mut self, other: &Self) {
        for (name, given) in &other.named {
            let member = self.named.entry(name.clone()).or_default();
            member.add(given.clone());
        }
        self.unnamed.add(other.unnamed.clone());
        self.elements.add(other.elements.clone());
    }

    fn add(&mut self, other: &Self) {
        self.add_own(other);
        self.prototype.add(other.prototype.clone());
    }
}

/// An object with `members`, given where it is made.
impl<'t> From<Members<'t>> for Given<'t> {
    fn from(members: Members<'t>) -> Self {
        let others = [&members.unnamed, &members.elements, &members.prototype];
        let holds_none = members.named.is_empty() && others.iter().all(|held| held.is_empty());
        Self {
            tables: Vec::new(),
            made: (!holds_none).then(|| Rc::new(members)),
        }
    }
}

/// Reads what the expressions of a unit give.
struct Values<'t> {
    scoping: &'t Scoping,
    traces: &'t Traces,
    /// What each object, array, call and assignment of the statement gives,
    /// for those read so far that give something.
    kept: BTreeMap<Key, Given<'t>>,
}

impl<'t> Values<'t> {
    /// What `expression` gives, once the objects, arrays, calls and assignments
    /// in it are kept.
    fn given(&self, expression: &Expression<'_>) -> Given<'t> {
        let mut given = Given::default();
        let mut left = vec![expression];
        while let Some(expression) = left.pop() {
            match transparent(expression) {
                Expression::Identifier(identifier) => {
                    if let Some(held) = self.traces.named(identifier, self.scoping) {
                        given.add_table(held, identifier.span);
                    }
                }
                Expression::ConditionalExpression(conditional) => {
                    left.extend([&conditional.consequent, &conditional.alternate]);
                }
                Expression::LogicalExpression(logical) => {
                    // An object is true, so `&&` never gives one on its left.
                    if logical.operator != LogicalOperator::And {
                        left.push(&logical.left);
                    }
                    left.push(&logical.right);
                }
                Expression::SequenceExpression(sequence) => {
                    left.extend(sequence.expressions.last());
                }
                Expression::AwaitExpression(awaited) => left.push(&awaited.argument),
                Expression::ChainExpression(chain) => match &chain.expression {
                    ChainElement::TSNonNullExpression(asserted) => left.push(&asserted.expression),
                    ChainElement::CallExpression(call) => given.add(self.kept_at(call.span)),
                    element => {
                        if let Some(member) = element.as_member_expression() {
                            given.add(self.member(member));
                        }
                    }
                },
                other => given.add(match other.as_member_expression() {
                    Some(member) => self.member(member),
                    // One of those kept, or it gives nothing.
                    None => self.kept_at(other.span()),
                }),
            }
        }
        given
    }

    fn kept_at(&self, place: Span) -> Given<'t> {
        self.kept.get(&key(place)).cloned().unwrap_or_default()
    }

    fn keep(&mut self, place: Span, given: Given<'t>) {
        if !given.is_empty() {
            self.kept.insert(key(place), given);
        }
    }

    /// Drop what is kept of `statement`, which nothing outside of it reads.
    fn end(&mut self, statement: &Statement<'_>) {
        drop(self.kept.split_off(&(statement.span().start, 0)));
    }

    /// What reading `member` gives.
    fn member(&self, member: &MemberExpression<'_>) -> Given<'t> {
        let mut members = vec![member];
        let mut object = member.object();
        while let Some(member) = member_of(object) {
            members.push(member);
            object = member.object();
        }
        let mut given = self.given(object);
        for member in members.into_iter().rev() {
            given = given.at(member.span()).member(name_of(member).as_deref());
        }
        given
    }

    fn read_object(&mut self, object: &ObjectExpression<'_>) {
        let mut members = Members::default();
        self.write_members(&mut members, object);
        if let Some(prototype) = prototype_of(object) {
            members.prototype = self.given(prototype);
        }
        self.keep(object.span, members.into());
    }

    fn read_array(&mut self, array: &ArrayExpression<'_>) {
        let mut members = Members::default();
        // How many elements a spread gives is known only when the code runs.
        let mut spread_yet = false;
        for (index, element) in array.elements.iter().enumerate() {
            match element {
                ArrayExpressionElement::SpreadElement(spread) => {
                    spread_yet = true;
                    let given = self.given(&spread.argument).member(None);
                    members.elements.add(given);
                }
                element => {
                    let given = element.as_expression().map(|element| self.given(element));
                    let given = given.unwrap_or_default();
                    if spread_yet {
                        members.elements.add(given);
                    } else {
                        members.set(Some(&index.to_string()), given);
                    }
                }
            }
        }
        self.keep(array.span, members.into());
    }

    /// Copy to the object with `members` those of what `source` gives.
    fn copy_members(&self, members: &mut Members<'t>, source: &Expression<'_>) {
        match transparent(source) {
            Expression::ObjectExpression(object) => self.write_members(members, object),
            source => members.copy(&self.given(source)),
        }
    }

    /// Give the object with `members` each that the literal `object` has of its
    /// own, in the place of one of the same name it had before.
    fn write_members(&self, members: &mut Members<'t>, object: &ObjectExpression<'_>) {
        for property in &object.properties {
            match property {
                ObjectPropertyKind::ObjectProperty(property) if sets_prototype(property) => {}
                ObjectPropertyKind::ObjectProperty(property) => members.set(
                    property.key.static_name().as_deref(),
                    self.given(&property.value),
                ),
                ObjectPropertyKind::SpreadProperty(spread) => {
                    self.copy_members(members, &spread.argument);
                }
            }
        }
    }

    /// Copy to the object with `members` those of what each of `sources`
    /// gives, as `Object.assign()` does.
    fn copy_each(&self, members: &mut Members<'t>, sources: &[Argument<'_>]) {
        for source in sources {
            let own = members.named.remove("__proto__");
            match source {
                Argument::SpreadElement(spread) => {
                    members.copy(&self.given(&spread.argument).member(None));
                }
                source => {
                    if let Some(source) = source.as_expression() {
                        self.copy_members(members, source);
                    }
                }
            }
            // It sets each member, and to set one of this name sets the
            // prototype, but only to an object. That an object with such a
            // member, or without a prototype, gets a member instead is not
            // followed: it keeps what it had.
            if let Some(prototype) = members.named.remove("__proto__") {
                members.prototype.add(prototype);
            }
            members.set(Some("__proto__"), own.unwrap_or_default());
        }
    }

    /// The object that `call` fills, and what it copies the members of, if
    /// `call` is one of the global `Object.assign()`.
    fn object_assign<'x, 'a>(
        &self,
        call: &'x CallExpression<'a>,
    ) -> Option<(&'x Expression<'a>, &'x [Argument<'a>])> {
        let callee = member_of(&call.callee)?;
        let Expression::Identifier(object) = transparent(callee.object()) else {
            return None;
        };
        if object.name != "Object"
            || !object.is_global_reference(self.scoping)
            || name_of(callee).as_deref() != Some("assign")
        {
            return None;
        }
        let (filled, sources) = call.arguments.split_first()?;
        Some((filled.as_expression()?, sources))
    }
}

/// Whether `assignment` gives the object on its right as it is, and does not
/// make another value with it, as `+=` does.
fn gives_as_it_is(assignment: &AssignmentExpression<'_>) -> bool {
    assignment.operator.is_assign() || assignment.operator.is_logical()
}

/// The member that `expression` reads, also in an optional chain.
fn member_of<'x, 'a>(expression: &'x Expression<'a>) -> Option<&'x MemberExpression<'a>> {
    match transparent(expression) {
        Expression::ChainExpression(chain) => match &chain.expression {
            ChainElement::TSNonNullExpression(asserted) => member_of(&asserted.expression),
            element => element.as_member_expression(),
        },
        other => other.as_member_expression(),
    }
}

/// The name of the member that `member` is, unless it is known only when the
/// code runs.
fn name_of<'x>(member: &'x MemberExpression<'_>) -> Option<Cow<'x, str>> {
    let MemberExpression::ComputedMemberExpression(computed) = member else {
        return member.static_property_name().map(Cow::Borrowed);
    };
    match transparent(&computed.expression) {
        // As the names of an object literal are read.
        Expression::NumericLiteral(number) => Some(number.value.to_string().into()),
        name => static_string(name).map(Cow::Borrowed),
    }
}

/// Whether `name` is one that an element of an array may have.
fn is_index(name: &str) -> bool {
    name.bytes().all(|byte| byte.is_ascii_digit())
}

/// What the literal `object` has for its prototype, if it says so.
fn prototype_of<'x, 'a>(object: &'x ObjectExpression<'a>) -> Option<&'x Expression<'a>> {
    object
        .properties
        .iter()
        .find_map(|property| match property {
            ObjectPropertyKind::ObjectProperty(property) if sets_prototype(property) => {
                Some(&property.value)
            }
            _ => None,
        })
}

/// The member that `target` writes, also in one of TypeScript's assertions,
/// which change nothing at run time.
fn written_member<'x, 'a>(
    target: &'x SimpleAssignmentTarget<'a>,
) -> Option<&'x MemberExpression<'a>> {
    target
        .as_member_expression()
        .or_else(|| member_of(target.get_expression()?))
}

/// Finds what a unit does with the tables that hold text that may change the
/// text.
struct Uses<'t> {
    values: Values<'t>,
    /// Where each value is written that is made text there.
    shown: &'t BTreeSet<Key>,
    found: BTreeSet<(Span, TableUse)>,
}

impl<'t> Uses<'t> {
    /// Note the write of `member` if it is one of a table that holds text,
    /// and return whether it is.
    fn write(&mut self, member: &MemberExpression<'_>) -> bool {
        let written = !self.values.given(member.object()).tables.is_empty();
        if written {
            self.found.insert((member.span(), TableUse::Written));
        }
        written
    }

    /// Note each table of `given`, which is put in an object.
    fn store(&mut self, given: &Given<'t>) {
        given.each(&mut |place| {
            self.found.insert((place, TableUse::Stored));
        });
    }

    /// Note what giving `given` to a variable stores: the tables in an object
    /// made there. A table itself gets another name, and what is done through
    /// one is not followed.
    fn give_to_variable(&mut self, given: Given<'t>) {
        self.store(&Given {
            tables: Vec::new(),
            ..given
        });
    }

    /// Note what giving `given` to `target` writes and stores.
    fn assign(&mut self, target: &AssignmentTarget<'_>, given: Given<'t>) {
        match target {
            AssignmentTarget::ArrayAssignmentTarget(array) => {
                for (index, element) in array.elements.iter().enumerate() {
                    if let Some(element) = element {
                        self.assign_or_default(element, given.member(Some(&index.to_string())));
                    }
                }
                if let Some(rest) = &array.rest {
                    let made = given.made;
                    let mut left = made.map_or_else(Members::default, Rc::unwrap_or_clone);
                    for index in 0..array.elements.len() {
                        left.set(Some(&index.to_string()), Given::default());
                    }
                    // What is left counts from zero again.
                    let left = Members {
                        elements: Given::from(left).member(None),
                        ..Members::default()
                    };
                    self.assign(&rest.target, left.into());
                }
            }
            AssignmentTarget::ObjectAssignmentTarget(object) => {
                let mut left = Members::default();
                if object.rest.is_some() {
                    left.copy(&given);
                }
                for property in &object.properties {
                    match property {
                        // It is given to a variable of the same name.
                        AssignmentTargetProperty::AssignmentTargetPropertyIdentifier(property) => {
                            let name = Some(property.binding.name.as_str());
                            let mut given = given.member(name);
                            if let Some(default) = &property.init {
                                given.add(self.values.given(default));
                            }
                            self.give_to_variable(given);
                            left.set(name, Given::default());
                        }
                        AssignmentTargetProperty::AssignmentTargetPropertyProperty(property) => {
                            let name = property.name.static_name();
                            self.assign_or_default(
                                &property.binding,
                                given.member(name.as_deref()),
                            );
                            left.set(name.as_deref(), Given::default());
                        }
                    }
                }
                if let Some(rest) = &object.rest {
                    self.assign(&rest.target, left.into());
                }
            }
            target => {
                let member = target
                    .as_simple_assignment_target()
                    .and_then(written_member);
                match member {
                    Some(member) => {
                        if !self.write(member) {
                            self.store(&given);
                        }
                    }
                    None => self.give_to_variable(given),
                }
            }
        }
    }

    fn assign_or_default(
        &mut self,
        target: &AssignmentTargetMaybeDefault<'_>,
        mut given: Given<'t>,
    ) {
        match target {
            AssignmentTargetMaybeDefault::AssignmentTargetWithDefault(with) => {
                given.add(self.values.given(&with.init));
                self.assign(&with.binding, given);
            }
            target => {
                if let Some(target) = target.as_assignment_target() {
                    self.assign(target, given);
                }
            }
        }
    }

    fn read_assignment(&mut self, assignment: &AssignmentExpression<'_>) {
        let mut given = Given::default();
        if gives_as_it_is(assignment) {
            given = self.values.given(&assignment.right);
        }
        self.values.keep(assignment.span, given.clone());
        let written = [&assignment.right, transparent(&assignment.right)];
        if written
            .iter()
            .any(|value| self.shown.contains(&key(value.span())))
        {
            given = Given::default();
        }
        self.assign(&assignment.left, given);
    }

    fn read_call(&mut self, call: &CallExpression<'_>) {
        let Some((filled, sources)) = self.values.object_assign(call) else {
            return;
        };
        let mut given = self.values.given(filled);
        if !given.tables.is_empty() && !sources.is_empty() {
            self.found.insert((call.span, TableUse::Written));
        } else if !matches!(
            transparent(filled),
            // An object made there is in no other yet. Where the call gives it
            // is what puts it in one.
            Expression::ObjectExpression(_) | Expression::ArrayExpression(_)
        ) {
            let mut put = Members::default();
            self.values.copy_each(&mut put, sources);
            self.store(&put.into());
        }
        let mut members = given
            .made
            .take()
            .map_or_else(Members::default, Rc::unwrap_or_clone);
        self.values.copy_each(&mut members, sources);
        given.add(members.into());
        self.values.keep(call.span, given);
    }
}

impl<'a> Visit<'a> for Uses<'_> {
    fn visit_statement(&mut self, statement: &Statement<'a>) {
        walk::walk_statement(self, statement);
        self.values.end(statement);
    }

    fn visit_object_expression(&mut self, object: &ObjectExpression<'a>) {
        walk::walk_object_expression(self, object);
        self.values.read_object(object);
    }

    fn visit_array_expression(&mut self, array: &ArrayExpression<'a>) {
        walk::walk_array_expression(self, array);
        self.values.read_array(array);
    }

    fn visit_assignment_expression(&mut self, assignment: &AssignmentExpression<'a>) {
        walk::walk_assignment_expression(self, assignment);
        self.read_assignment(assignment);
    }

    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        walk::walk_call_expression(self, call);
        self.read_call(call);
    }

    fn visit_update_expression(&mut self, update: &UpdateExpression<'a>) {
        walk::walk_update_expression(self, update);
        if let Some(member) = written_member(&update.argument) {
            self.write(member);
        }
    }

    fn visit_unary_expression(&mut self, unary: &UnaryExpression<'a>) {
        walk::walk_unary_expression(self, unary);
        if unary.operator == UnaryOperator::Delete {
            if let Some(member) = member_of(&unary.argument) {
                self.write(member);
            }
        }
    }

    fn visit_for_in_statement(&mut self, statement: &ForInStatement<'a>) {
        walk::walk_for_in_statement(self, statement);
        // It gives names, which are strings.
        if let Some(target) = statement.left.as_assignment_target() {
            self.assign(target, Given::default());
        }
    }

    fn visit_for_of_statement(&mut self, statement: &ForOfStatement<'a>) {
        walk::walk_for_of_statement(self, statement);
        if let Some(target) = statement.left.as_assignment_target() {
            let each = self.values.given(&statement.right).member(None);
            self.assign(target, each);
        }
    }
}

#[cfg(test)]
mod tests {
    use oxc_allocator::Allocator;

    use super::*;
    use crate::binding;
    use crate::grammar::Grammar;
    use crate::test_support::{bindings, parse, reporter, PRELUDE};

    const TABLE: &str = "const t = { save: intent('Save'), form: { title: intent('Title') } }\n";

    /// What `text`, after the intrinsics' import, does with its tables that
    /// may change their text: the text of each place, and what is done there.
    fn uses(text: &str) -> Vec<(String, TableUse)> {
        let text = format!("{PRELUDE}{text}");
        let allocator = Allocator::default();
        let parsed = parse(&allocator, &text, Grammar::TsModule);
        let mut reporter = reporter(&text);
        let intrinsics = binding::scan(parsed.program, &bindings(), &mut reporter).unwrap();
        let scoping = parsed.semantic.scoping();
        let traces = Traces::of(parsed.program, scoping, &intrinsics, &BTreeMap::new());
        table_uses(parsed.program, scoping, &traces, &BTreeSet::new())
            .into_iter()
            .map(|(span, table_use)| {
                let place = &text[span.start as usize..span.end as usize];
                (place.to_owned(), table_use)
            })
            .collect()
    }

    /// How many ways lead to the tables that `value` gives, after `TABLE`.
    fn ways(value: &str) -> usize {
        let text = format!("{PRELUDE}{TABLE};{value}\n");
        let allocator = Allocator::default();
        let parsed = parse(&allocator, &text, Grammar::TsModule);
        let mut reporter = reporter(&text);
        let intrinsics = binding::scan(parsed.program, &bindings(), &mut reporter).unwrap();
        let scoping = parsed.semantic.scoping();
        let traces = Traces::of(parsed.program, scoping, &intrinsics, &BTreeMap::new());
        let Some(Statement::ExpressionStatement(statement)) = parsed.program.body.last() else {
            panic!("{value} is an expression");
        };
        let mut uses = Uses {
            values: Values {
                scoping,
                traces: &traces,
                kept: BTreeMap::new(),
            },
            shown: &BTreeSet::new(),
            found: BTreeSet::new(),
        };
        uses.visit_expression(&statement.expression);
        let mut ways = 0;
        let given = uses.values.given(&statement.expression);
        given.each(&mut |_| ways += 1);
        ways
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
            &format!("{TABLE}const cache = {{}}\n;{text}"),
            TableUse::Stored,
        )
    }

    const NONE: [&str; 0] = [];

    #[test]
    fn a_write_to_a_value_or_a_function_is_no_table_write() {
        assert_eq!(
            written("const save = intent('Save')\nfunction label() { return intent('Hi') }\nsave.x = 1\nlabel.y = 2\n"),
            NONE
        );
    }

    #[test]
    fn a_write_to_an_object_that_holds_no_text_is_no_table_write() {
        // Such as one that is filled later, and shown nowhere.
        assert_eq!(
            written("const cache = {}\ncache[key] = value\ncache.a.b = value\ndelete cache[key]\n"),
            NONE
        );
    }

    #[test]
    fn a_write_to_a_table_that_holds_no_text_in_another_is_no_table_write() {
        assert_eq!(
            written(
                "const cache = {}\nconst wrapper = { cache }\nwrapper.cache.item = 1\nwrapper['cache'].item = 1\n\
                 const t = { save: intent('Save'), options: {} }\nt.options.wide = true\n"
            ),
            NONE
        );
    }

    #[test]
    fn a_write_to_a_member_a_table_lacks_changes_no_text() {
        // There is no such object, so the write throws.
        assert_eq!(written(&format!("{TABLE}t.other.title = 'x'\n")), NONE);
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
    fn a_write_through_a_computed_member_of_a_table_is_found() {
        assert_eq!(
            written(&format!("{TABLE}t['form'].title = 'x'\n")),
            ["t['form'].title"]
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
    fn a_write_in_an_assertion_is_found() {
        assert_eq!(
            written(&format!(
                "{TABLE}t.save! = 'x'\n;(t.save as any) = 'x'\n;(<any>t.save)++\n;[t.form!] = [{{}}]\n"
            )),
            ["t.save", "t.save", "t.save", "t.form"]
        );
    }

    #[test]
    fn a_write_to_whatever_gives_a_table_is_found() {
        for text in [
            "(flag ? other : t).save = 'x'",
            "(other ?? t).save = 'x'",
            "(other && t).save = 'x'",
            "(0, t).save = 'x'",
            "(value = t).save = 'x'",
            "[t][0].save = 'x'",
            "({ a: t }).a.save = 'x'",
            "({ ...t }).form.title = 'x'",
            "Object.assign(other, { form: t }).form.save = 'x'",
            "(t?.form!).title = 'x'",
            "(await t).save = 'x'",
        ] {
            let text = format!("{TABLE};{text}\n");
            assert_eq!(written(&text).len(), 1, "{text}");
        }
    }

    #[test]
    fn a_table_that_a_call_fills_is_written_there() {
        for call in [
            "Object.assign(t, other)",
            "Object.assign(t.form, { title: 'x' })",
            "Object.assign(flag ? other : t, other)",
            "Object.assign?.(t, ...others)",
            // Whatever is put in it, a table that holds text too.
            "Object.assign(t, { form: t.form })",
        ] {
            assert_eq!(
                uses(&format!("{TABLE}value = {call}.length\n")),
                [(call.to_owned(), TableUse::Written)],
                "{call}"
            );
        }
        // The call gives the table, so that a member of it is one of the table.
        assert_eq!(
            written(&format!("{TABLE}Object.assign(t, other).save = 'x'\n")),
            [
                "Object.assign(t, other)".to_owned(),
                "Object.assign(t, other).save".to_owned()
            ]
        );
    }

    #[test]
    fn a_call_that_fills_no_table_that_holds_text_writes_none() {
        for call in [
            // Nothing is put in it.
            "Object.assign(t)",
            "Object.assign({}, t.form)",
            "Object.assign(other, t.form)",
            "Object.assign(empty, { a: 1 })",
            "Object.assign({ ...t }, { save: 'x' })",
            "Object.assign([t], { a: 1 })",
            "Object.freeze(t)",
            "own.assign(t, other)",
        ] {
            let text = format!("{TABLE}const empty = {{ of: {{}} }}\n{call}\n");
            assert_eq!(written(&text), NONE, "{call}");
        }
    }

    #[test]
    fn a_write_to_an_object_made_there_changes_no_table() {
        assert_eq!(
            uses(&format!(
                "{TABLE};({{ ...t }}).save = 'x'\n;({{ a: t }}).a = 'x'\n;[t][0] = 'x'\nObject.assign({{}}, t).save = 'x'\n"
            )),
            []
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
                "{TABLE}delete t['save']\ndelete t?.save\ndelete t?.['form']\ndelete t?.save!\n"
            )),
            ["t['save']", "t?.save", "t?.['form']", "t?.save"]
        );
    }

    #[test]
    fn a_delete_of_a_member_in_parentheses_is_found() {
        assert_eq!(written(&format!("{TABLE}delete (t.save)\n")), ["t.save"]);
    }

    #[test]
    fn a_write_inside_another_expression_is_found() {
        assert_eq!(
            written(&format!(
                "{TABLE}x = t.save = 'y'\n!(t.form = 'z')\nother[t.a = 'a']++\nuse(t.b = 'b')\n"
            )),
            ["t.save", "t.form", "t.a", "t.b"]
        );
    }

    #[test]
    fn a_write_in_a_loop_is_found() {
        assert_eq!(
            written(&format!(
                "{TABLE}for (const a of list) {{ t.save = a }}\nfor (const b in list) {{ t.form = b }}\n"
            )),
            ["t.save", "t.form"]
        );
    }

    #[test]
    fn a_read_through_another_operator_is_no_write() {
        assert_eq!(
            written(&format!("{TABLE}typeof t.save\n!t.save\nvoid t.save\n")),
            NONE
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

    #[test]
    fn a_table_put_in_another_object_is_found_whatever_the_object_is() {
        for text in [
            "cache.form = t\n",
            "cache[key] = t\n",
            "cache.a.b = t\n",
            "cache.form! = t\n",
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
            "[cache.form = other] = [t]\n",
            "[[cache.form]] = [[t]]\n",
            "({ form: cache.form } = { form: t })\n",
            "({ form: cache.form = t } = {})\n",
            "for (cache.form of [t]) {}\n",
            "for ({ form: cache.form } of [{ form: t }]) {}\n",
            "for (cache.forms[i++] of [other, t]) {}\n",
            "Object.assign(cache, { form: t })\n",
            "Object.assign(cache, other, t)\n",
            "(Object.assign)(cache, { form: t })\n",
            "(Object as any).assign(cache, { form: t })\n",
            "Object['assign'](cache, { form: t })\n",
            "Object?.assign(cache, { form: t })\n",
            "(Object?.assign)(cache, { form: t })\n",
            "Object.assign?.(cache, { form: t })\n",
            "Object.assign(cache, ...[other, { form: t }])\n",
        ] {
            assert_eq!(stored(text), ["t"], "{text}");
        }
    }

    #[test]
    fn a_table_is_found_in_whatever_gives_it() {
        for (value, found) in [
            ("t.form", "t.form"),
            ("t['form']", "t['form']"),
            ("t?.form", "t?.form"),
            ("t?.form!", "t?.form"),
            ("t?.[key]!", "t?.[key]"),
            ("t[key]", "t[key]"),
            ("(t)", "t"),
            ("flag ? t : other", "t"),
            ("flag ? other : t", "t"),
            ("t ?? other", "t"),
            ("other || t", "t"),
            ("t || other", "t"),
            ("other && t", "t"),
            ("(other, t)", "t"),
            ("await t", "t"),
            ("value = t", "t"),
            ("value ??= t", "t"),
            ("(flag ? t : other).form", "(flag ? t : other).form"),
            ("{ count: 1, form: t.form }", "t.form"),
            ("{ ...t }", "t"),
            ("{ ...{ form: t } }", "t"),
            ("{ ...(flag ? { form: t } : other) }", "t"),
            ("{ ...(flag ? { [key]: t } : other) }", "t"),
            ("{ a: other, b: t }[key]", "t"),
            ("{ a: other, b: t }.b", "t"),
            ("[1, t.form]", "t.form"),
            ("[...[t]]", "t"),
            ("[t, ...other]", "t"),
            ("[other, t][index]", "t"),
            ("[other, t][1]", "t"),
            ("Object.assign({}, { form: t })", "t"),
            ("Object.assign({ form: t }, other)", "t"),
            ("Object.assign({}, other, t)", "t"),
            ("Object.assign(t, {})", "t"),
            ("Object.assign(other, { form: t }).form", "t"),
            ("Object.assign(flag ? {} : [], { form: t })", "t"),
            ("Object.assign({}, ...[{ form: t }]).form", "t"),
            ("Object?.assign({}, { form: t })", "t"),
            ("Object?.assign({}, { form: t })!", "t"),
        ] {
            assert_eq!(
                stored(&format!("cache.form = {value}\n")),
                [found],
                "{value}"
            );
        }
    }

    #[test]
    fn a_pattern_puts_the_tables_it_takes_in_an_object() {
        for text in [
            "({ form: cache.form } = t)\n",
            "({ [key]: cache.form } = t)\n",
            "({ save: value, ...cache.rest } = t)\n",
            "({ save, ...cache.rest } = t)\n",
            "[value, cache.form] = [1, t]\n",
            "[value, cache.form] = [...other, t]\n",
            "[cache.form] = [...other, t]\n",
            "[value, ...cache.rest] = [1, t]\n",
            "[value, ...[cache.form]] = [1, t]\n",
        ] {
            assert_eq!(stored(text), ["t"], "{text}");
        }
    }

    #[test]
    fn a_pattern_puts_nothing_it_leaves_or_gives_to_a_name_in_an_object() {
        for text in [
            "({ save: cache.save } = t)\n",
            "({ form: { title: cache.title } } = t)\n",
            "({ form: value, ...cache.rest } = t)\n",
            "({ form, ...cache.rest } = t)\n",
            "[value, cache.title] = [t, t.save]\n",
            "[value, ...cache.rest] = [t, t.save]\n",
            "[, cache.title] = [t, t.save]\n",
            "({ form } = { form: 1, other: { a: t } })\n",
            "for ([value, cache.title] of [[t, t.save]]) {}\n",
        ] {
            assert_eq!(stored(text), NONE, "{text}");
        }
    }

    #[test]
    fn an_object_has_the_last_member_of_each_name() {
        for text in [
            "cache.form = { ...t, form: 1 }\n",
            "cache.form = { ...t, form: { ...t.form } }\n",
            "cache.form = { ...t, ...{ form: 1 } }\n",
            "cache.form = { ...t, ...({ form: 1 }) }\n",
            "cache.form = { form: t, get form() { return 1 } }\n",
            "cache.form = Object.assign({}, t, { form: 1 })\n",
            "cache.form = Object.assign({ form: t }, { form: 1 })\n",
            "Object.assign(cache, t, { form: 1 })\n",
        ] {
            assert_eq!(stored(text), NONE, "{text}");
        }
        assert_eq!(stored("cache.form = { ...t, form: t.form }\n"), ["t.form"]);
        // The later one may have no such member, or another one.
        for text in [
            "cache.form = { form: 1, ...t }\n",
            "cache.form = { ...t, ...other }\n",
            "cache.form = { ...t, [key]: 1 }\n",
            "cache.form = { [key]: t, [other]: 1 }\n",
            "cache.form = { ...t, ...(flag ? { form: 1 } : other) }\n",
            "cache.form = { title: t, ...(flag ? t.form : other) }\n",
            "Object.assign(cache, t, other)\n",
        ] {
            assert_eq!(stored(text), ["t"], "{text}");
        }
    }

    #[test]
    fn a_table_copied_after_another_takes_the_place_of_none_of_its_members() {
        for text in [
            "cache.form = { ...t, ...r }\n",
            "cache.form = Object.assign({}, t, r)\n",
            // `r` has the table of `t` by the time it is copied to itself.
            "cache.form = Object.assign(r, t, r).form\n",
        ] {
            let text = format!("const r = {{ form: intent('New') }}\n;{text}");
            assert_eq!(stored(&text), ["t"], "{text}");
        }
    }

    #[test]
    fn a_member_that_a_later_one_may_replace_is_either() {
        for text in [
            "cache.form = { form: t.form, ...(flag ? { form: t } : other) }\n",
            "cache.form = { form: t.form, ...(flag ? t : other) }\n",
            "cache.form = { form: { a: t.form }, ...(flag ? t : other) }\n",
        ] {
            assert_eq!(stored(text), ["t.form", "t"], "{text}");
        }
    }

    #[test]
    fn each_object_that_a_value_may_be_is_looked_in() {
        for text in [
            "cache.form = flag ? { form: t } : { form: t.form }\n",
            "cache.form = flag ? { __proto__: t } : { __proto__: t.form }\n",
        ] {
            assert_eq!(stored(text), ["t", "t.form"], "{text}");
        }
    }

    #[test]
    fn a_table_in_a_table_in_a_table_is_read_by_each_name_in_turn() {
        const DEEP: &str = "const deep = { a: { b: { c: intent('Deep') } } }\n";
        for (value, found) in [
            ("deep.a", Some("deep.a")),
            ("deep.a.b", Some("deep.a.b")),
            ("deep.a.b.c", None),
            ("deep.b.a", None),
            ("{ x: { y: t } }.x.y", Some("t")),
        ] {
            let text = format!("{DEEP}cache.form = {value}\n");
            assert_eq!(stored(&text).first().map(String::as_str), found, "{value}");
        }
    }

    #[test]
    fn an_object_is_never_what_the_left_of_and_gives() {
        for text in [
            "cache.title = t && t.save\n",
            "cache.title = t.form && t.form.title\n",
            "cache.title = t[key] && t[key].title\n",
            "cache.form = { form: t } && other\n",
            "(t && other).save = 'x'\n",
        ] {
            assert_eq!(
                uses(&format!("{TABLE}const cache = {{}}\n;{text}")),
                [],
                "{text}"
            );
        }
    }

    #[test]
    fn a_member_has_the_name_a_literal_spells_however_it_is_written() {
        const CODES: &str =
            "const codes = { 404: intent('Lost'), other: { title: intent('Oops') } }\n";
        for name in [
            "404",
            "'404'",
            "`404`",
            "('404')",
            "'404' as const",
            "(404)",
            "0x194",
        ] {
            let text = format!("{CODES}cache.text = codes[{name}]\n");
            assert_eq!(stored(&text), NONE, "{name}");
        }
        for name in ["'other'", "('other')", "404 + 1", "`${key}`"] {
            let text = format!("{CODES}cache.text = codes[{name}]\n");
            assert_eq!(stored(&text).len(), 1, "{name}");
        }
        assert_eq!(stored("cache.count = [1, t][0]\n"), NONE);
        assert_eq!(stored("cache.count = [, t][0]\n"), NONE);
    }

    #[test]
    fn a_table_beside_a_function_with_statements_of_its_own_is_found() {
        for text in [
            "cache.form = { list: [t], run() { use(1) } }\n",
            "cache.form = { ...{ form: t }, run: () => { use([t]) } }\n",
        ] {
            assert_eq!(stored(text), ["t"], "{text}");
        }
    }

    #[test]
    fn an_element_of_an_array_has_an_index_for_a_name() {
        for text in [
            "cache.count = [t].length\n",
            "cache.count = [...other, t].length\n",
            "cache.count = [t, ...(flag ? [t] : [])].length\n",
            "cache.count = { ...[...other, t] }.length\n",
            "({ length: cache.count } = [...other, t])\n",
        ] {
            assert_eq!(stored(text), NONE, "{text}");
        }
        for text in [
            "cache.form = [...other, t][1]\n",
            "cache.form = [...other, t]['1']\n",
            "cache.form = [...other, t][key]\n",
            "cache.form = { ...[...other, t] }[1]\n",
            "({ 1: cache.form } = [...other, t])\n",
        ] {
            assert_eq!(stored(text), ["t"], "{text}");
        }
    }

    #[test]
    fn a_member_of_a_name_known_at_run_time_may_have_any() {
        for text in [
            "cache.form = { [key]: t }.length\n",
            "cache.form = { ...{ [key]: t } }.length\n",
            "cache.form = Object.assign({}, { [key]: t }).length\n",
            "cache.form = (flag ? [...other] : { [key]: t }).length\n",
            "({ length: cache.form } = { [key]: t })\n",
        ] {
            assert_eq!(stored(text), ["t"], "{text}");
        }
    }

    #[test]
    fn a_table_is_found_through_the_object_whose_prototype_it_is() {
        for text in [
            "cache.form = { __proto__: t }\n",
            "cache.form = { '__proto__': t }\n",
            "cache.form = { __proto__: t }.__proto__\n",
            "cache.form = { __proto__: t }.form\n",
            "cache.form = { __proto__: t }[key]\n",
            "cache.form = { __proto__: { a: t } }.a\n",
            "cache.form = (flag ? { __proto__: t } : { a: 1 }).form\n",
            "cache.form = (flag ? { a: t.form } : { __proto__: t }).form\n",
            "cache.form = Object.assign({ __proto__: t }, other)\n",
            "({ form: cache.form } = { __proto__: t })\n",
            "[, ...cache.form] = { __proto__: [1, t] }\n",
            // A member of that name leaves the prototype as it is.
            "cache.form = { __proto__: t, ['__proto__']: 1 }\n",
            "cache.form = { ['__proto__']: 1, __proto__: t }\n",
            // To set one sets the prototype, but only to an object.
            "cache.form = Object.assign({}, { ['__proto__']: t }).form\n",
            "cache.form = Object.assign({}, ...[{ ['__proto__']: t }]).form\n",
            "cache.form = Object.assign({ __proto__: t }, { ['__proto__']: 1 })\n",
            "cache.form = Object.assign({}, { ['__proto__']: t }, { ['__proto__']: 1 })\n",
            // Nothing is kept of the object's own member, as it gives no table.
            "cache.form = { __proto__: t, form: 1 }.form\n",
        ] {
            assert_eq!(stored(text), ["t"], "{text}");
        }
    }

    #[test]
    fn a_prototype_that_a_call_may_replace_is_either() {
        let text =
            "cache.form = Object.assign({ __proto__: t }, { ['__proto__']: flag ? t.form : 1 })\n";
        assert_eq!(stored(text), ["t", "t.form"]);
    }

    #[test]
    fn a_member_of_a_prototype_has_its_own_name() {
        for text in [
            "cache.title = { __proto__: t }.save\n",
            "cache.title = { __proto__: { a: t } }.b\n",
        ] {
            assert_eq!(stored(text), NONE, "{text}");
        }
    }

    #[test]
    fn a_name_known_at_run_time_is_not_that_of_a_prototype() {
        let flat = "const flat = { title: intent('Title') }\n";
        for (text, wanted) in [
            ("cache.title = { a: flat }[key]\n", &["flat"][..]),
            ("cache.title = { __proto__: { a: flat } }[key]\n", &["flat"]),
            ("cache.title = { __proto__: flat }[key]\n", &[]),
            ("cache.title = { ['__proto__']: flat }[key]\n", &["flat"]),
        ] {
            assert_eq!(stored(&format!("{flat};{text}")), wanted, "{text}");
        }
    }

    #[test]
    fn a_copy_of_an_object_does_not_have_its_prototype() {
        for text in [
            "cache.form = { ...{ __proto__: t } }\n",
            "cache.form = { ...(flag ? { __proto__: t } : other) }\n",
            "Object.assign(cache, { __proto__: t })\n",
            "Object.assign(cache, flag ? { __proto__: t } : other)\n",
            "({ ...cache.form } = { __proto__: t })\n",
            "cache.form = { ...Object.assign({}, { ['__proto__']: t }) }\n",
        ] {
            assert_eq!(stored(text), NONE, "{text}");
        }
        // Each of these is a member of the object's own.
        for text in [
            "cache.form = { ...{ ['__proto__']: t } }\n",
            "cache.form = { ...(flag ? { ['__proto__']: t } : other) }\n",
            "Object.assign(cache, { ['__proto__']: t })\n",
            "({ ...cache.form } = { ['__proto__']: t })\n",
            "cache.form = { ...Object.assign({ ['__proto__']: t }, { a: 1 }) }\n",
        ] {
            assert_eq!(stored(text), ["t"], "{text}");
        }
    }

    #[test]
    fn a_member_with_the_name_of_the_prototype_is_like_any_other() {
        for text in [
            "cache.form = { ['__proto__']: t }.form\n",
            "cache.form = { [`__proto__`]: t }.form\n",
            "cache.form = Object.assign({ ['__proto__']: t }, { a: 1 }).form\n",
            "({ form: cache.form } = { ['__proto__']: t })\n",
            "cache.form = { ['__proto__']: t, ['__proto__']: 1 }\n",
            "cache.form = { ['__proto__']: t, ...{ ['__proto__']: 1 } }\n",
            "({ ['__proto__']: other, ...cache.form } = { ['__proto__']: t })\n",
        ] {
            assert_eq!(stored(text), NONE, "{text}");
        }
        for text in [
            "cache.form = { ['__proto__']: t }.__proto__\n",
            "cache.form = { ['__proto__']: { a: t } }.__proto__.a\n",
            "({ __proto__: cache.form } = { ['__proto__']: t })\n",
            "cache.form = Object.assign({ ['__proto__']: t }, other).__proto__\n",
        ] {
            assert_eq!(stored(text), ["t"], "{text}");
        }
    }

    #[test]
    fn a_variable_with_the_name_of_the_prototype_is_put_in_a_member() {
        let own = "const __proto__ = { form: { title: intent('Title') } }\n";
        let text = format!("{own};cache.form = {{ __proto__ }}.form\n");
        assert_eq!(stored(&text), NONE);
        let text = format!("{own};cache.form = {{ __proto__ }}\n");
        assert_eq!(stored(&text), ["__proto__"]);
    }

    #[test]
    fn a_table_is_found_through_any_number_of_copies() {
        // Each of them may give either of two objects, and the work does not
        // double with each.
        let mut value = "{ form: t }".to_owned();
        for _ in 0..40 {
            value = format!("Object.assign(flag ? {{}} : {{ a: 1 }}, {value})");
        }
        assert_eq!(stored(&format!("cache.form = {value}\n")), ["t"]);
    }

    #[test]
    fn one_way_leads_to_a_table_in_objects_in_each_other() {
        // With two, the work would double with each of them.
        for (object, read) in [
            ("{ a: @ }", ".a"),
            ("{ a: @ }", "[key]"),
            ("{ ...{ a: @ } }", "[key]"),
            ("Object.assign(other, { a: @ })", "[key]"),
            ("[...other, @]", "[0]"),
            ("[...[@]]", "[key]"),
            ("(flag ? { a: @ } : other)", ".a"),
            ("{ __proto__: { a: @ } }", ""),
            ("{ __proto__: { a: @ } }", ".a"),
            ("{ __proto__: { a: @ } }", "[key]"),
            ("{ ['__proto__']: { a: @ } }", "[key]"),
            ("{ ['__proto__']: @ }", "[key]"),
            ("Object.assign({}, { ['__proto__']: @ })", ".__proto__"),
            ("Object.assign({}, { ['__proto__']: { a: @ } })", "[key]"),
            ("{ __proto__: { __proto__: @ } }", ".__proto__"),
            ("{ __proto__: { __proto__: { a: @ } } }", ".__proto__"),
            ("{ ...{ ['__proto__']: { __proto__: @ } } }", ".__proto__"),
        ] {
            let mut value = "t".to_owned();
            for _ in 0..8 {
                value = format!("({}){read}", object.replace('@', &value));
            }
            assert_eq!(ways(&value), 1, "{object}{read}");
        }
        let nest = |levels| "({ __proto__: ".repeat(levels) + "t" + &" })".repeat(levels);
        assert_eq!(ways(&(nest(8) + &".__proto__".repeat(8))), 1);
    }

    #[test]
    fn a_write_to_an_object_is_none_to_its_prototype() {
        for text in [
            "({ __proto__: t }).save = 'x'\n",
            "({ __proto__: { __proto__: t } }).__proto__.save = 'x'\n",
        ] {
            assert_eq!(written(&format!("{TABLE};{text}")), NONE, "{text}");
        }
        assert_eq!(
            written(&format!(
                "{TABLE};({{ __proto__: t }}).__proto__.save = 'x'\n"
            )),
            ["({ __proto__: t }).__proto__.save"]
        );
    }

    #[test]
    fn a_table_that_the_code_only_passes_by_is_put_in_no_object() {
        for text in [
            "cache.form = (t, other)\n",
            "cache.text += t\n",
            "cache.form = value += t\n",
            "cache.form = { a: t.save, b: t }.a\n",
            "cache.form = t === other\n",
            "Object.assign(t, other)\n",
            "for (cache.name in t) {}\n",
        ] {
            assert_eq!(stored(text), NONE, "{text}");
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
            "for (cache.title of [t.save]) {}\n",
        ] {
            assert_eq!(stored(text), NONE, "{text}");
        }
    }

    #[test]
    fn a_copy_of_a_table_put_in_another_object_is_not_the_table() {
        for text in [
            "cache.form = { ...t.form }\n",
            "cache.form = structuredClone(t)\n",
            "cache.form = Object.assign({}, t.form)\n",
            "Object.assign(cache, t.form)\n",
            "({ title: cache.title } = t.form)\n",
            "cache.form = [...t.form]\n",
        ] {
            assert_eq!(stored(text), NONE, "{text}");
        }
    }

    #[test]
    fn a_table_that_holds_no_text_may_be_put_anywhere() {
        assert_eq!(
            stored("const form = { options: {} }\ncache.form = form\nObject.assign(cache, form)\n"),
            NONE
        );
    }

    #[test]
    fn a_table_given_to_a_name_is_put_in_no_object() {
        assert_eq!(
            stored("let current = t\ncurrent = t\n;[current] = [t]\n;({ current } = { current: t })\n;({ form: current = t } = {})\nfor (current of [t]) {}\nfor (const each of [t]) {}\n"),
            NONE
        );
    }

    #[test]
    fn a_table_in_an_object_that_is_given_to_a_name_is_put_in_that_object() {
        for text in [
            "state = { ...state, form: t }\n",
            "state = [...state, t]\n",
            "state = Object.assign({}, state, { form: t })\n",
            "state ??= { form: t }\n",
            "use(state = { form: t })\n",
            "[state] = [{ form: t }]\n",
            "[state = { form: t }] = []\n",
            "({ state } = { state: { form: t } })\n",
            "({ state = { form: t } } = {})\n",
            "({ save: value, ...state } = t)\n",
            "for (state of [{ form: t }]) {}\n",
        ] {
            assert_eq!(stored(&format!("let state\n;{text}")), ["t"], "{text}");
        }
    }

    #[test]
    fn a_table_in_an_object_that_is_declared_or_passed_on_is_not_followed() {
        for text in [
            "const list = [t]\n",
            "let state = { form: t }\n",
            "const { state = { form: t } } = {}\n",
            "for (const each of [{ form: t }]) {}\n",
            "class Page { form = { form: t } }\n",
            "use({ form: t })\n",
            "cache.list.push({ form: t })\n",
        ] {
            assert_eq!(stored(text), NONE, "{text}");
        }
    }

    #[test]
    fn a_table_put_in_a_table_that_holds_text_is_found_as_a_write() {
        assert_eq!(
            uses(&format!(
                "{TABLE}const other = {{ a: intent('A') }}\nt.form = other\n"
            )),
            [("t.form".to_owned(), TableUse::Written)]
        );
    }

    #[test]
    fn a_table_put_in_two_places_by_one_pattern_is_found_at_each() {
        assert_eq!(
            uses(&format!(
                "{TABLE}const other = {{ a: intent('A') }}\n;[t.form, rest.form] = [other, other]\n"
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
            assert_eq!(stored(text), NONE, "{text}");
        }
    }

    #[test]
    fn a_table_copied_into_an_object_made_there_is_put_in_none_yet() {
        assert_eq!(
            stored("const copy = Object.assign({}, t)\nconst cast = Object.assign({} as any, t)\nconst list = Object.assign([], [t])\nconst other = { ...t }\n"),
            NONE
        );
    }
}
