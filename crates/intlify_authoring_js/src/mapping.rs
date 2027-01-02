// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! Following an `intentNodes()` mapping that an identifier names to the
//! plain object a `const` declaration of the unit holds, and finding the code
//! of the unit that writes one of that object's properties.
//!
//! The object may be held by a `const` declaration directly or through other
//! `const` declarations that only rename it, wherever in the unit they are
//! written. One walk of the unit, made only when a use names its mapping by
//! an identifier, records how each `const` binding is initialized and which
//! members the unit writes, so a declaration or a write after the call is
//! found as one before it is. Each `const` object literal is read as a
//! mapping during that walk, with records of its own: they reach the unit's
//! records only when a use names the object, and only once. After the walk,
//! which object each binding holds, and which members are written through
//! the bindings that hold each object, are found once for the unit, so a
//! use costs a lookup however many renamings lead to its object.
//!
//! A member is written by assignment, also in a destructuring pattern or the
//! head of a `for`-`in` or `for`-`of` loop, by `delete`, or by an update.
//! Such a write through a binding that holds the object would change the
//! names the build checked, so a use of the object as a mapping stops the
//! build. Any other use of the object, such as handing it to a function, is
//! left to the binding, which reads the names again at each call.
//!
//! An object another unit declares is held, in the same way, by the import
//! that names it and the `const` bindings that rename that import, so the
//! members written through them are found too.

use std::collections::{BTreeMap, BTreeSet};

use intlify_authoring::{Diagnostic, SourceSnapshot};
use oxc_ast::ast::{
    AssignmentExpression, AssignmentTarget, AssignmentTargetMaybeDefault, AssignmentTargetProperty,
    BindingPattern, ChainElement, Expression, ForInStatement, ForOfStatement, Program,
    SimpleAssignmentTarget, UnaryExpression, UnaryOperator, UpdateExpression,
    VariableDeclarationKind, VariableDeclarator,
};
use oxc_ast::AstKind;
use oxc_ast_visit::{walk, Visit};
use oxc_semantic::{Scoping, SymbolId};
use oxc_span::Span;

use crate::explicit::PROBE_INTERVAL;
use crate::limits::JsAuthoringLimits;
use crate::parameters;
use crate::producer::failure::ProducerFailure;
use crate::producer::report::Reporter;
use crate::syntax::transparent;

/// What reading an object literal as a mapping gave: its names, or none
/// when it cannot be read, and the records the reading made.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Reading {
    pub(crate) names: Option<Vec<String>>,
    pub(crate) records: Box<[Diagnostic]>,
}

/// An object literal a `const` declaration initializes its binding with:
/// where it is written, and what reading it gave.
#[derive(Debug)]
struct Object {
    span: Span,
    reading: Reading,
}

/// The object a mapping's binding holds: where it is written, what reading
/// it gave, and each member of it the unit writes, in source order, as the
/// walk meets them.
#[derive(Debug)]
pub(crate) struct Mapping<'s> {
    pub(crate) span: Span,
    pub(crate) reading: &'s Reading,
    pub(crate) writes: &'s [Span],
}

/// What one walk of a unit found about its `const` bindings and the members
/// it writes.
#[derive(Debug, Default)]
pub(crate) struct Survey {
    /// Each binding a `const` declaration initializes with an object
    /// literal, with that object.
    objects: BTreeMap<SymbolId, Object>,
    /// The imports that name an object another unit declares.
    imports: BTreeSet<SymbolId>,
    /// Each binding that holds an object or such an import, directly or
    /// through renamings, with the binding of the object or the import.
    holders: BTreeMap<SymbolId, SymbolId>,
    /// The members written through the bindings that hold each object or
    /// import, by the object's binding or the import, in source order.
    written: BTreeMap<SymbolId, Vec<Span>>,
}

impl Survey {
    /// Walk `program`, whose bindings `imports` each name an object another
    /// unit declares, asking `cancelled` as the recognizer's walk does.
    pub(crate) fn of<C>(
        program: &Program<'_>,
        scoping: &Scoping,
        text: &str,
        limits: &JsAuthoringLimits,
        source: &SourceSnapshot,
        imports: &BTreeSet<SymbolId>,
        cancelled: &C,
    ) -> Result<Self, ProducerFailure>
    where
        C: Fn() -> bool + ?Sized,
    {
        let mut walk = Walk {
            scoping,
            text,
            limits,
            source,
            cancelled,
            visited: 0,
            failure: None,
            objects: BTreeMap::new(),
            renamings: Vec::new(),
            writes: Vec::new(),
        };
        walk.visit_program(program);
        match walk.failure {
            Some(failure) => Err(failure),
            None => Ok(Self::resolved(
                walk.objects,
                imports.clone(),
                &walk.renamings,
                &walk.writes,
            )),
        }
    }

    /// Find which object each binding holds, and the members written through
    /// the bindings that hold each, from what the walk recorded.
    ///
    /// Each binding renames one other at most, so the bindings that reach an
    /// object through renamings form a tree under it, which one pass from the
    /// object visits once each. A binding whose renamings end in a cycle, or
    /// at a binding that holds no object, is under none. An import is in a
    /// cycle too where the unit declares a `const` by its name that renames it,
    /// and that cycle is left where it is entered.
    fn resolved(
        objects: BTreeMap<SymbolId, Object>,
        imports: BTreeSet<SymbolId>,
        renamings: &[(SymbolId, SymbolId)],
        writes: &[(SymbolId, Span)],
    ) -> Self {
        let mut renamers: BTreeMap<SymbolId, Vec<SymbolId>> = BTreeMap::new();
        for (binding, target) in renamings {
            renamers.entry(*target).or_default().push(*binding);
        }
        let mut holders = BTreeMap::new();
        for object in objects.keys().chain(&imports) {
            let mut pending = vec![*object];
            while let Some(binding) = pending.pop() {
                if holders.insert(binding, *object).is_none() {
                    pending.extend(renamers.get(&binding).into_iter().flatten());
                }
            }
        }
        let mut written: BTreeMap<SymbolId, Vec<Span>> = BTreeMap::new();
        for (binding, member) in writes {
            if let Some(object) = holders.get(binding) {
                written.entry(*object).or_default().push(*member);
            }
        }
        Self {
            objects,
            imports,
            holders,
            written,
        }
    }

    /// The object `symbol` holds, through `const` declarations that only
    /// rename another binding, with each member of it written through any
    /// binding that holds it.
    pub(crate) fn mapping(&self, symbol: SymbolId) -> Option<Mapping<'_>> {
        let object = self.holders.get(&symbol)?;
        let Object { span, reading } = self.objects.get(object)?;
        Some(Mapping {
            span: *span,
            reading,
            writes: self.writes(*object),
        })
    }

    /// The import of another unit's object that `symbol` holds, through
    /// `const` declarations that only rename another binding.
    pub(crate) fn import(&self, symbol: SymbolId) -> Option<SymbolId> {
        self.holders
            .get(&symbol)
            .copied()
            .filter(|holder| self.imports.contains(holder))
    }

    /// The members written through the bindings that hold the object of
    /// `holder`, or the import `holder`, in source order.
    pub(crate) fn writes(&self, holder: SymbolId) -> &[Span] {
        self.written
            .get(&holder)
            .map(Vec::as_slice)
            .unwrap_or_default()
    }

    /// Each object a `const` declaration of the unit initializes its binding
    /// with, as [`Survey::mapping`] gives it for that binding.
    pub(crate) fn objects(&self) -> impl Iterator<Item = Mapping<'_>> {
        self.objects.iter().map(|(binding, object)| Mapping {
            span: object.span,
            reading: &object.reading,
            writes: self.writes(*binding),
        })
    }

    /// The imports that name another unit's object.
    pub(crate) fn imports(&self) -> &BTreeSet<SymbolId> {
        &self.imports
    }
}

struct Walk<'w, C: ?Sized> {
    scoping: &'w Scoping,
    text: &'w str,
    limits: &'w JsAuthoringLimits,
    source: &'w SourceSnapshot,
    cancelled: &'w C,
    visited: u32,
    /// The first operational failure. Once set, nothing more is recorded.
    failure: Option<ProducerFailure>,
    objects: BTreeMap<SymbolId, Object>,
    /// Each `const` binding that only renames another: the binding, and the
    /// one it renames.
    renamings: Vec<(SymbolId, SymbolId)>,
    /// Each member written whose object is a binding, in source order: the
    /// binding, and the member.
    writes: Vec<(SymbolId, Span)>,
}

impl<C> Walk<'_, C>
where
    C: Fn() -> bool + ?Sized,
{
    /// Record what a `const` declarator initializes its binding with.
    fn declarator(&mut self, declarator: &VariableDeclarator<'_>) -> Result<(), ProducerFailure> {
        if declarator.kind != VariableDeclarationKind::Const {
            return Ok(());
        }
        let (BindingPattern::BindingIdentifier(binding), Some(init)) =
            (&declarator.id, &declarator.init)
        else {
            return Ok(());
        };
        let Some(symbol) = binding.symbol_id.get() else {
            return Ok(());
        };
        match transparent(init) {
            Expression::ObjectExpression(object) => {
                let mut reporter = Reporter::new(self.source.clone(), u64::MAX);
                let bindings = parameters::read_object(
                    object,
                    self.text,
                    self.limits,
                    &mut reporter,
                    &parameters::ELEMENTS,
                )?;
                let reading = Reading {
                    names: bindings.map(|bindings| {
                        bindings
                            .iter()
                            .map(|binding| binding.name().to_owned())
                            .collect()
                    }),
                    records: reporter.into_diagnostics(),
                };
                self.objects.insert(
                    symbol,
                    Object {
                        span: object.span,
                        reading,
                    },
                );
            }
            Expression::Identifier(identifier) => {
                if let Some(target) = identifier
                    .reference_id
                    .get()
                    .and_then(|reference| self.scoping.get_reference(reference).symbol_id())
                {
                    self.renamings.push((symbol, target));
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// Record the member `span` as written when its object, seen through
    /// wrappers, is a binding.
    fn member(&mut self, span: Span, object: &Expression<'_>) {
        let Expression::Identifier(identifier) = transparent(object) else {
            return;
        };
        if let Some(symbol) = identifier
            .reference_id
            .get()
            .and_then(|reference| self.scoping.get_reference(reference).symbol_id())
        {
            self.writes.push((symbol, span));
        }
    }

    /// Record the member an expression in a written position is, seen
    /// through wrappers and an optional chain.
    fn written(&mut self, expression: &Expression<'_>) {
        match transparent(expression) {
            Expression::StaticMemberExpression(member) => self.member(member.span, &member.object),
            Expression::ComputedMemberExpression(member) => {
                self.member(member.span, &member.object);
            }
            // `delete elements?.link` deletes the property whenever the
            // object is there.
            Expression::ChainExpression(chain) => match &chain.expression {
                ChainElement::StaticMemberExpression(member) => {
                    self.member(member.span, &member.object);
                }
                ChainElement::ComputedMemberExpression(member) => {
                    self.member(member.span, &member.object);
                }
                _ => {}
            },
            _ => {}
        }
    }

    fn simple(&mut self, target: &SimpleAssignmentTarget<'_>) {
        match target {
            SimpleAssignmentTarget::StaticMemberExpression(member) => {
                self.member(member.span, &member.object);
            }
            SimpleAssignmentTarget::ComputedMemberExpression(member) => {
                self.member(member.span, &member.object);
            }
            SimpleAssignmentTarget::TSAsExpression(wrapper) => self.written(&wrapper.expression),
            SimpleAssignmentTarget::TSSatisfiesExpression(wrapper) => {
                self.written(&wrapper.expression);
            }
            SimpleAssignmentTarget::TSNonNullExpression(wrapper) => {
                self.written(&wrapper.expression);
            }
            SimpleAssignmentTarget::TSTypeAssertion(wrapper) => self.written(&wrapper.expression),
            SimpleAssignmentTarget::AssignmentTargetIdentifier(_)
            | SimpleAssignmentTarget::PrivateFieldExpression(_) => {}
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
                    // A property's key is read, not written.
                    if let AssignmentTargetProperty::AssignmentTargetPropertyProperty(property) =
                        property
                    {
                        self.maybe_default(&property.binding);
                    }
                }
                if let Some(rest) = &object.rest {
                    self.target(&rest.target);
                }
            }
            _ => {
                if let Some(simple) = target.as_simple_assignment_target() {
                    self.simple(simple);
                }
            }
        }
    }

    fn maybe_default(&mut self, target: &AssignmentTargetMaybeDefault<'_>) {
        match target {
            // The default value is read, not written.
            AssignmentTargetMaybeDefault::AssignmentTargetWithDefault(default) => {
                self.target(&default.binding);
            }
            _ => {
                if let Some(target) = target.as_assignment_target() {
                    self.target(target);
                }
            }
        }
    }
}

impl<'a, C> Visit<'a> for Walk<'_, C>
where
    C: Fn() -> bool + ?Sized,
{
    fn enter_node(&mut self, _kind: AstKind<'a>) {
        self.visited = self.visited.wrapping_add(1);
        if self.visited.is_multiple_of(PROBE_INTERVAL)
            && self.failure.is_none()
            && (self.cancelled)()
        {
            self.failure = Some(ProducerFailure::Cancelled);
        }
    }

    fn visit_variable_declarator(&mut self, declarator: &VariableDeclarator<'a>) {
        if self.failure.is_none() {
            if let Err(failure) = self.declarator(declarator) {
                self.failure = Some(failure);
            }
        }
        walk::walk_variable_declarator(self, declarator);
    }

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
            self.written(&unary.argument);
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
    use std::cell::Cell;
    use std::fmt::Write;

    use oxc_allocator::Allocator;
    use oxc_ast::ast::IdentifierReference;
    use oxc_semantic::ReferenceId;

    use super::*;
    use crate::grammar::Grammar;
    use crate::limits::tests::generous;
    use crate::test_support::{at, parse, reporter};

    type Range = (u64, u64);

    fn range(span: Span) -> Range {
        (u64::from(span.start), u64::from(span.end))
    }

    /// The reference of the identifier that starts at `at`.
    struct Find {
        at: u32,
        found: Option<ReferenceId>,
    }

    impl<'a> Visit<'a> for Find {
        fn visit_identifier_reference(&mut self, identifier: &IdentifierReference<'a>) {
            if identifier.span.start == self.at {
                self.found = identifier.reference_id.get();
            }
        }
    }

    /// What the identifier after the last `use(` in `text` names: the range
    /// of the object a `const` declaration holds, the names reading it gave
    /// and the details of its records, and the range of each write of it.
    type Followed = (Range, Option<Vec<String>>, Vec<String>, Vec<Range>);

    fn followed(grammar: Grammar, text: &str) -> Option<Followed> {
        let arena = Allocator::default();
        let parsed = parse(&arena, text, grammar);
        let scoping = parsed.semantic.scoping();
        let mut find = Find {
            at: text.rfind("use(").expect("the text has a use") as u32 + 4,
            found: None,
        };
        find.visit_program(parsed.program);
        let reference = find.found.expect("an identifier follows the use");
        let reporter = reporter(text);
        let survey = Survey::of(
            parsed.program,
            scoping,
            text,
            &generous(),
            reporter.source(),
            &BTreeSet::new(),
            &|| false,
        )
        .expect("the walk runs");
        let mapping = survey.mapping(scoping.get_reference(reference).symbol_id()?)?;
        Some((
            range(mapping.span),
            mapping.reading.names.clone(),
            mapping
                .reading
                .records
                .iter()
                .map(|record| record.detail().expect("a detail").as_str().to_owned())
                .collect(),
            mapping.writes.iter().copied().map(range).collect(),
        ))
    }

    fn followed_js(text: &str) -> Option<Followed> {
        followed(Grammar::JsModule, text)
    }

    fn names(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_owned()).collect()
    }

    #[test]
    fn a_const_object_is_found_wherever_its_declaration_is_written() {
        // Before the use, after it, and inside the function that uses it.
        for text in [
            "const elements = { a, 'b': f }\nexport function render() { use(elements) }\n",
            "export function render() { use(elements) }\nconst elements = { a, 'b': f }\n",
            "export function render() {\n  const elements = { a, 'b': f }\n  use(elements)\n}\n",
        ] {
            assert_eq!(
                followed_js(text),
                Some((
                    at(text, "{ a, 'b': f }"),
                    Some(names(&["a", "b"])),
                    Vec::new(),
                    Vec::new()
                )),
                "{text}"
            );
        }
    }

    #[test]
    fn a_renaming_const_is_followed_to_the_object_it_holds() {
        let text =
            "const shared = { a }\nconst first = shared\nconst elements = (first)\nuse(elements)\n";
        assert_eq!(
            followed_js(text),
            Some((
                at(text, "{ a }"),
                Some(names(&["a"])),
                Vec::new(),
                Vec::new()
            ))
        );
        // A renaming written before the one it renames is followed too.
        let text = "function f() { use(second) }\nconst second = first\nconst first = shared\nconst shared = { a }\n";
        assert_eq!(
            followed_js(text),
            Some((
                at(text, "{ a }"),
                Some(names(&["a"])),
                Vec::new(),
                Vec::new()
            ))
        );
        // TypeScript's assertions change no value, on either side.
        let text = "const elements = ({ a } as Elements)\nconst other = elements!\nuse(other)\n";
        assert_eq!(
            followed(Grammar::TsModule, text),
            Some((
                at(text, "{ a }"),
                Some(names(&["a"])),
                Vec::new(),
                Vec::new()
            ))
        );
    }

    #[test]
    fn a_binding_that_does_not_hold_a_const_object_is_not_followed() {
        for text in [
            // A global, which nothing in the unit declares.
            "use(elements)\n",
            "let elements = { a }\nuse(elements)\n",
            "var elements = { a }\nuse(elements)\n",
            "function render(elements) { use(elements) }\n",
            "import { elements } from './elements'\nuse(elements)\n",
            "const { elements } = all\nuse(elements)\n",
            "const elements = make()\nuse(elements)\n",
            "const elements = all.elements\nuse(elements)\n",
            "const elements = flag ? a : b\nuse(elements)\n",
            "let shared = { a }\nconst elements = shared\nuse(elements)\n",
            // A cycle of renamings holds nothing, nor does a binding that
            // renames one in it.
            "const a = b\nconst b = a\nuse(a)\n",
            "const c = a\nconst a = b\nconst b = a\nuse(c)\n",
            "const a = a\nuse(a)\n",
        ] {
            assert_eq!(followed_js(text), None, "{text}");
        }
    }

    #[test]
    fn an_object_that_cannot_be_read_keeps_its_records_for_the_use() {
        let text = "const elements = { ...more, a() {} }\nuse(elements)\n";
        assert_eq!(
            followed_js(text),
            Some((
                at(text, "{ ...more, a() {} }"),
                None,
                vec!["element-spread".to_owned(), "element-accessor".to_owned()],
                Vec::new()
            ))
        );
    }

    #[test]
    fn each_write_of_a_property_is_found_in_source_order() {
        // Each statement ends with a semicolon, since one that starts with
        // `(` or `[` would otherwise continue the line before it.
        for (write, member) in [
            ("elements.a = b", "elements.a"),
            ("elements['a'] = b", "elements['a']"),
            ("elements[name] = b", "elements[name]"),
            ("elements.a ??= b", "elements.a"),
            ("elements.a++", "elements.a"),
            ("--elements.a", "elements.a"),
            ("delete elements.a", "elements.a"),
            ("delete elements['a']", "elements['a']"),
            ("delete (elements.a)", "elements.a"),
            ("delete elements?.a", "elements?.a"),
            ("[elements.a] = list", "elements.a"),
            ("[elements.a = b] = list", "elements.a"),
            ("[...elements.a] = list", "elements.a"),
            ("({ x: elements.a } = all)", "elements.a"),
            ("({ x: elements.a = b } = all)", "elements.a"),
            ("({ ...elements.a } = all)", "elements.a"),
            ("for (elements.a in all) {}", "elements.a"),
            ("for (elements.a of list) {}", "elements.a"),
            ("(elements).a = b", "(elements).a"),
        ] {
            let text = format!("const elements = {{ a }};\n{write};\nuse(elements);\n");
            let (_, _, _, writes) = followed_js(&text).expect("the object is held");
            assert_eq!(writes, [at(&text, member)], "{write}");
        }
        // TypeScript's assertions around the member or its object.
        for (write, member) in [
            ("(elements.a as F) = b", "elements.a"),
            ("(elements.a satisfies F) = b", "elements.a"),
            ("elements.a! = b", "elements.a"),
            ("(<F>elements.a) = b", "elements.a"),
            ("(elements as E).a = b", "(elements as E).a"),
            ("elements!.a = b", "elements!.a"),
        ] {
            let text = format!("const elements = {{ a }};\n{write};\nuse(elements);\n");
            let (_, _, _, writes) = followed(Grammar::TsModule, &text).expect("the object is held");
            assert_eq!(writes, [at(&text, member)], "{write}");
        }
        let text = "export function render() {\n  use(elements)\n  elements.b = c\n}\nconst elements = { a }\ndelete elements.a\n";
        let (_, _, _, writes) = followed_js(text).expect("the object is held");
        assert_eq!(writes, [at(text, "elements.b"), at(text, "elements.a")]);
    }

    #[test]
    fn a_write_through_a_renaming_const_is_found_and_one_through_let_is_not() {
        let text = "const elements = { a }\nconst other = elements\nother.a = b\nuse(elements)\n";
        let (_, _, _, writes) = followed_js(text).expect("the object is held");
        assert_eq!(writes, [at(text, "other.a")]);
        // The use may name either binding.
        let text = "const elements = { a }\nconst other = elements\nelements.a = b\nuse(other)\n";
        let (_, _, _, writes) = followed_js(text).expect("the object is held");
        assert_eq!(writes, [at(text, "elements.a")]);
        // A renaming of a renaming holds the object, wherever it is written.
        let text = "function f() {\n  const second = first\n  second.a = b\n}\nconst first = elements\nconst elements = { a }\nuse(elements)\n";
        let (_, _, _, writes) = followed_js(text).expect("the object is held");
        assert_eq!(writes, [at(text, "second.a")]);
        // A `let` may later hold another value, so writes through it are
        // left to the binding's check at each call.
        let text = "const elements = { a }\nlet other = elements\nother.a = b\nuse(elements)\n";
        let (_, _, _, writes) = followed_js(text).expect("the object is held");
        assert_eq!(writes, Vec::<Range>::new());
    }

    #[test]
    fn a_long_chain_of_renamings_is_followed_in_whichever_order_it_is_written() {
        // Each renaming is written before the one it renames, the object
        // last, and a write goes through a binding in the middle.
        let mut text = String::from("use(r0)\n");
        for index in 0..500 {
            writeln!(text, "const r{index} = r{}", index + 1).unwrap();
        }
        text.push_str("r250.a = b\nconst r500 = { a }\n");
        assert_eq!(
            followed_js(&text),
            Some((
                at(&text, "{ a }"),
                Some(names(&["a"])),
                Vec::new(),
                vec![at(&text, "r250.a")]
            ))
        );
    }

    #[test]
    fn a_write_through_a_binding_that_holds_another_object_is_that_objects() {
        let writes =
            "const elements = { a }\nconst other = { b }\nconst alias = other\nalias.b = c\nother.b = d\n";
        let text = format!("{writes}use(elements)\n");
        let (span, _, _, written) = followed_js(&text).expect("the object is held");
        assert_eq!(span, at(&text, "{ a }"));
        assert_eq!(written, Vec::<Range>::new());
        let text = format!("{writes}use(alias)\n");
        let (span, _, _, written) = followed_js(&text).expect("the object is held");
        assert_eq!(span, at(&text, "{ b }"));
        assert_eq!(written, [at(&text, "alias.b"), at(&text, "other.b")]);
    }

    #[test]
    fn a_use_that_writes_no_property_of_the_object_is_not_a_write() {
        for other in [
            "x = elements.a",
            "elements.a()",
            "elements.a.b = c",
            "elements.a.b++",
            "delete elements.a.b",
            "f(elements)",
            "Object.assign(elements, more)",
            "x = { ...elements }",
            "x = elements",
            "other[elements] = b",
            "other[elements.a] = b",
            "({ [elements.a]: x } = all)",
            "[x = elements.a] = list",
            "for (x in elements.a) {}",
            "for (x of elements.a) {}",
            "x = typeof elements.a",
            "x = -elements.a",
            "let elements2 = elements",
        ] {
            let text = format!("const elements = {{ a }};\n{other};\nuse(elements);\n");
            let (_, _, _, writes) = followed_js(&text).expect("the object is held");
            assert_eq!(writes, Vec::<Range>::new(), "{other}");
        }
        // A binding of the same name in another scope is another binding.
        let text =
            "const elements = { a }\nfunction f(elements) { elements.a = b }\nuse(elements)\n";
        let (_, _, _, writes) = followed_js(text).expect("the object is held");
        assert_eq!(writes, Vec::<Range>::new());
    }

    #[test]
    fn an_import_that_a_const_by_its_name_renames_is_reached_once() {
        for (text, holders) in [
            ("const save = save\n", &["save"][..]),
            (
                "const one = save\nconst save = one\nconst two = save\n",
                &["one", "save", "two"],
            ),
        ] {
            let text = format!("import {{ save }} from './words'\n{text}");
            let arena = Allocator::default();
            let parsed = parse(&arena, &text, Grammar::TsModule);
            let scoping = parsed.semantic.scoping();
            let root = scoping.root_scope_id();
            let import = scoping.find_binding(root, "save".into()).unwrap();
            let survey = Survey::of(
                parsed.program,
                scoping,
                &text,
                &generous(),
                reporter(&text).source(),
                &BTreeSet::from([import]),
                &|| false,
            )
            .unwrap();
            let mut held: Vec<&str> = Vec::new();
            for symbol in scoping.iter_bindings_in(root) {
                if survey.import(symbol) == Some(import) {
                    held.push(scoping.symbol_name(symbol));
                }
            }
            held.sort_unstable();
            assert_eq!(held, holders, "{text}");
        }
    }

    #[test]
    fn the_walk_asks_the_probe_once_per_interval_and_stops_when_it_answers() {
        let mut text = String::new();
        for index in 0..1100 {
            writeln!(text, "x{index};").unwrap();
        }
        let arena = Allocator::default();
        let parsed = parse(&arena, &text, Grammar::JsModule);
        let reporter = reporter(&text);
        let asked = Cell::new(0);
        let survey = Survey::of(
            parsed.program,
            parsed.semantic.scoping(),
            &text,
            &generous(),
            reporter.source(),
            &BTreeSet::new(),
            &|| {
                asked.set(asked.get() + 1);
                false
            },
        );
        assert!(survey.is_ok());
        // Each statement is two nodes, after the program's.
        assert_eq!(asked.get(), (1 + 2 * 1100) / PROBE_INTERVAL);
        let survey = Survey::of(
            parsed.program,
            parsed.semantic.scoping(),
            &text,
            &generous(),
            reporter.source(),
            &BTreeSet::new(),
            &|| true,
        );
        assert!(matches!(survey, Err(ProducerFailure::Cancelled)));
    }
}
