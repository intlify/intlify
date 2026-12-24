// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! The string literals and templates nothing decides about.
//!
//! A string a reader may see is either a message, kept as written on
//! purpose, or no text at all, and only its author knows which. So each
//! string literal and each template that holds a letter is asked about, a
//! warning at its place, unless something already decides it:
//!
//! - it is a message: a literal the analysis localizes, the message
//!   `intent()` or `intentNodes()` is given, or what an `mf2` tag holds, but
//!   no string among the values the message is shown with;
//! - it is kept as written: what `noIntent()` holds, or a string of a
//!   statement's own that an annotation marks with `noIntent`, which is none
//!   of a statement, a function or a class inside it;
//! - it stops the analysis where it is written, at a known destination;
//! - or it is written where a string is never text a reader sees: a module's
//!   name, a directive, a type, a key, a selector, an event's name, a class,
//!   an attribute that holds no text, a URL, a locale or a format, what is
//!   compared, or what only a developer reads, such as a console's message.
//!
//! The places are decided by how the code is written, not by what a value
//! is: no type is known. A place holds no text where its value is written,
//! or is made from what is written: a branch of a condition, an operand, a
//! part of a template, an entry of an array or an object. What only leads to
//! the value is a place of its own: what another call or a tag is given,
//! what is assigned, and the code of a function.
//!
//! A unit of data may hold more strings than are any use to list. Past a
//! bound, one record at the end stands for the rest, so that no unit fails
//! for what it is asked about, and nothing is left out without a word.

use std::collections::BTreeSet;

use intlify_authoring::ReasonFamily;
use oxc_allocator::Vec as ArenaVec;
use oxc_ast::ast::{
    Argument, ArrowFunctionExpression, AssignmentExpression, AssignmentTarget, BinaryExpression,
    BindingIdentifier, BindingPattern, CallExpression, Class, ComputedMemberExpression, Directive,
    ExportAllDeclaration, ExportNamedDeclaration, Expression, Function, IdentifierReference,
    ImportDeclaration, ImportExpression, NewExpression, Program, PropertyKey, Statement,
    StringLiteral, SwitchCase, TSEnumMember, TSImportEqualsDeclaration, TSModuleDeclaration,
    TSType, TaggedTemplateExpression, TemplateElement, TemplateLiteral, VariableDeclarator,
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
use crate::profile::{shown_attribute, sink_attribute, JsAuthoringProfile};
use crate::span::{Ranges, SpanReporter};
use crate::syntax::{static_string, transparent};

/// How many nodes the walk enters between two cancellation probes.
const PROBE_INTERVAL: u32 = 1024;

type Key = (u32, u32);

const fn key(span: Span) -> Key {
    (span.start, span.end)
}

/// The methods each argument of which holds no text, whatever they are
/// called on: what a string is searched for or compared with, a selector, a
/// tag, an element's name, a property of a style, and a locale or a format.
const QUIET_METHODS: [&str; 34] = [
    "attachShadow",
    "closest",
    "createElement",
    "createElementNS",
    "endsWith",
    "getAttributeNS",
    "getElementById",
    "getElementsByClassName",
    "getElementsByName",
    "getElementsByTagName",
    "getElementsByTagNameNS",
    "getPropertyValue",
    "hasAttributeNS",
    "includes",
    "indexOf",
    "lastIndexOf",
    "localeCompare",
    "match",
    "matchAll",
    "matches",
    "querySelector",
    "querySelectorAll",
    "removeAttributeNS",
    "removeProperty",
    "search",
    "setProperty",
    "split",
    "startsWith",
    "test",
    "toLocaleDateString",
    "toLocaleLowerCase",
    "toLocaleString",
    "toLocaleTimeString",
    "toLocaleUpperCase",
];

/// The methods whose first argument holds no text: a key, an attribute's or
/// an event's name, what is replaced, or where something is inserted.
const FIRST_QUIET_METHODS: [&str; 18] = [
    "addEventListener",
    "delete",
    "get",
    "getAttribute",
    "getItem",
    "has",
    "hasAttribute",
    "insertAdjacentElement",
    "insertAdjacentHTML",
    "insertAdjacentText",
    "removeAttribute",
    "removeEventListener",
    "removeItem",
    "replace",
    "replaceAll",
    "set",
    "setItem",
    "toggleAttribute",
];

/// The methods that only say whether something is in what they are called
/// on, or where: that is searched, and shown by no such call.
const SEARCHES: [&str; 7] = [
    "endsWith",
    "includes",
    "indexOf",
    "lastIndexOf",
    "localeCompare",
    "search",
    "startsWith",
];

/// The methods whose value is made from what they are given, as it is from
/// what they are called on.
const COMPOSITIONS: [&str; 6] = [
    "concat",
    "join",
    "padEnd",
    "padStart",
    "replace",
    "replaceAll",
];

/// The methods of a `classList` each argument of which is a class.
const CLASS_LIST_METHODS: [&str; 5] = ["add", "contains", "remove", "replace", "toggle"];

/// The globals each argument of whose call holds no text: a URL, or what
/// only a developer reads.
const QUIET_CALLS: [&str; 11] = [
    "AggregateError",
    "Error",
    "EvalError",
    "RangeError",
    "ReferenceError",
    "SyntaxError",
    "TypeError",
    "URIError",
    "fetch",
    "open",
    "require",
];

/// The globals whose first argument holds no text: an event's name.
const FIRST_QUIET_CALLS: [&str; 2] = ["addEventListener", "removeEventListener"];

/// The constructors each argument of which holds no text.
const QUIET_CONSTRUCTORS: [&str; 17] = [
    "AggregateError",
    "DOMException",
    "Date",
    "Error",
    "EvalError",
    "EventSource",
    "Headers",
    "RangeError",
    "ReferenceError",
    "RegExp",
    "Request",
    "SyntaxError",
    "TypeError",
    "URIError",
    "URL",
    "URLSearchParams",
    "WebSocket",
];

/// The constructors of what `append()` puts a name and a value into.
const ENTRY_LISTS: [&str; 3] = ["FormData", "Headers", "URLSearchParams"];

/// The properties that hold one of them.
const ENTRY_PROPERTIES: [&str; 2] = ["headers", "searchParams"];

/// The names of the global object, which each global is a property of.
const GLOBAL_OBJECTS: [&str; 3] = ["globalThis", "self", "window"];

/// Every argument of a call.
const ALL: usize = usize::MAX;

/// The properties whose value holds no text.
const QUIET_PROPERTIES: [&str; 15] = [
    "action",
    "className",
    "dir",
    "href",
    "htmlFor",
    "id",
    "lang",
    "method",
    "name",
    "rel",
    "role",
    "src",
    "style",
    "target",
    "type",
];

/// The attributes whose value holds no text.
const QUIET_ATTRIBUTES: [&str; 15] = [
    "action", "class", "dir", "for", "href", "id", "lang", "method", "name", "rel", "role", "src",
    "style", "target", "type",
];

/// What is known of a unit before its strings are asked about.
#[derive(Debug)]
pub(crate) struct Known<'k> {
    pub(crate) profile: &'k JsAuthoringProfile,
    pub(crate) intrinsics: &'k IntrinsicSymbols,
    /// The ranges of the unit's declarations and of what it already reports.
    pub(crate) decided: Vec<(u64, u64)>,
    /// The statements an annotation marks with `noIntent`.
    pub(crate) kept: BTreeSet<Key>,
}

/// Warn at each string of the unit that nothing decides about, at `listed`
/// of them one by one.
pub(crate) fn ask<C>(
    parsed: &Parsed<'_>,
    known: Known<'_>,
    listed: u64,
    reporter: &mut Reporter,
    cancelled: &C,
) -> Result<(), ProducerFailure>
where
    C: Fn() -> bool + ?Sized,
{
    let names = Names(parsed.semantic.scoping());
    let mut variables = Variables {
        names,
        profile: known.profile,
        silent: imported_silent(parsed.program, known.profile),
        entries: BTreeSet::new(),
    };
    variables.visit_program(parsed.program);
    let mut asker = Asker {
        names,
        intrinsics: known.intrinsics,
        silent: variables.silent,
        entries: variables.entries,
        kept: &known.kept,
        statement: None,
        quiet: false,
        of_super: 0,
        asked: Vec::new(),
        visited: 0,
        cancelled,
        failure: None,
    };
    asker.visit_program(parsed.program);
    if let Some(failure) = asker.failure {
        return Err(failure);
    }
    let decided = Ranges::new(known.decided);
    let undecided: Vec<Span> = asker
        .asked
        .into_iter()
        .filter(|span| !decided.hold(*span))
        .collect();
    let family = ReasonFamily::AuthoringFormUnsupported;
    // The strings take no more records than the unit has left, one of which
    // says how many are not listed, where there are any.
    let listed = usize::try_from(listed).unwrap_or(usize::MAX);
    let room = usize::try_from(reporter.room()).unwrap_or(usize::MAX);
    let shown = if undecided.len() <= listed.min(room) {
        undecided.len()
    } else {
        listed.min(room.saturating_sub(1))
    };
    let (each, rest) = undecided.split_at(shown);
    for span in each {
        reporter.warn(family, detail::text_undecided(), *span)?;
    }
    if let (Some(first), Some(last)) = (rest.first(), rest.last()) {
        reporter.warn(
            family,
            detail::text_undecided_rest(),
            Span::new(first.start, last.end),
        )?;
    }
    Ok(())
}

/// The names `pattern` binds to the value it is given, or to a member of
/// it, and not to a default, which may be bound in its place, nor to an item
/// of a list, which a module is not.
fn bound_to_value<'p, 'a>(
    pattern: &'p BindingPattern<'a>,
    found: &mut Vec<&'p BindingIdentifier<'a>>,
) {
    match pattern {
        BindingPattern::BindingIdentifier(identifier) => found.push(identifier),
        BindingPattern::ObjectPattern(object) => {
            for property in &object.properties {
                bound_to_value(&property.value, found);
            }
            if let Some(rest) = &object.rest {
                bound_to_value(&rest.argument, found);
            }
        }
        BindingPattern::ArrayPattern(_) | BindingPattern::AssignmentPattern(_) => {}
    }
}

/// The bindings the unit imports from a module whose functions take no text.
fn imported_silent(program: &Program<'_>, profile: &JsAuthoringProfile) -> BTreeSet<SymbolId> {
    program
        .body
        .iter()
        .filter_map(|statement| match statement {
            Statement::ImportDeclaration(import) if profile.is_silent(&import.source.value) => {
                import.specifiers.as_ref()
            }
            _ => None,
        })
        .flatten()
        .filter_map(|specifier| specifier.local().symbol_id.get())
        .collect()
}

/// What the names of a unit stand for.
#[derive(Clone, Copy)]
struct Names<'s>(&'s Scoping);

impl Names<'_> {
    /// The binding of the unit `expression` names, if it names one.
    fn symbol(self, expression: &Expression<'_>) -> Option<SymbolId> {
        let Expression::Identifier(identifier) = transparent(expression) else {
            return None;
        };
        self.0
            .get_reference(identifier.reference_id.get()?)
            .symbol_id()
    }

    /// Whether `identifier` names a global, no binding of the unit.
    fn is_unbound(self, identifier: &IdentifierReference<'_>) -> bool {
        identifier
            .reference_id
            .get()
            .is_some_and(|reference| self.0.get_reference(reference).symbol_id().is_none())
    }

    /// The global `expression` names, by its name or as a property of the
    /// global object.
    fn global<'x>(self, expression: &'x Expression<'_>) -> Option<&'x str> {
        if let Expression::Identifier(identifier) = transparent(expression) {
            return self
                .is_unbound(identifier)
                .then_some(identifier.name.as_str());
        }
        let (object, name) = property(expression)?;
        self.global(object)
            .is_some_and(|object| GLOBAL_OBJECTS.contains(&object))
            .then_some(name)
    }

    /// Whether `expression` makes a list of entries, which `append()` puts a
    /// name and a value into.
    fn makes_entries(self, expression: &Expression<'_>) -> bool {
        matches!(
            transparent(expression),
            Expression::NewExpression(new)
                if self.global(&new.callee).is_some_and(|name| ENTRY_LISTS.contains(&name))
        )
    }
}

/// Finds the variables of a unit that hold, for good, the functions of a
/// module that takes no text, as `await import()` gives it, or a list of
/// entries.
struct Variables<'s> {
    names: Names<'s>,
    profile: &'s JsAuthoringProfile,
    /// The bindings of the modules whose functions take no text.
    silent: BTreeSet<SymbolId>,
    /// The variables that hold a list of entries.
    entries: BTreeSet<SymbolId>,
}

impl Variables<'_> {
    /// Whether `expression` is `await import()` of a module whose functions
    /// take no text.
    fn imports_silent(&self, expression: &Expression<'_>) -> bool {
        let Expression::AwaitExpression(awaited) = transparent(expression) else {
            return false;
        };
        matches!(
            transparent(&awaited.argument),
            Expression::ImportExpression(import)
                if static_string(&import.source).is_some_and(|module| self.profile.is_silent(module))
        )
    }
}

impl<'a> Visit<'a> for Variables<'_> {
    fn visit_variable_declarator(&mut self, declarator: &VariableDeclarator<'a>) {
        if let Some(init) = &declarator.init {
            let mut bound = Vec::new();
            bound_to_value(&declarator.id, &mut bound);
            let held = bound
                .into_iter()
                .filter_map(|identifier| identifier.symbol_id.get())
                .filter(|&symbol| !self.names.0.symbol_is_mutated(symbol));
            if self.imports_silent(init) {
                self.silent.extend(held);
            } else if declarator.id.is_binding_identifier() && self.names.makes_entries(init) {
                self.entries.extend(held);
            }
        }
        walk::walk_variable_declarator(self, declarator);
    }

    fn visit_ts_type(&mut self, _type: &TSType<'a>) {}
}

struct Asker<'s, C: ?Sized> {
    names: Names<'s>,
    intrinsics: &'s IntrinsicSymbols,
    /// The bindings of the modules whose functions take no text.
    silent: BTreeSet<SymbolId>,
    /// The variables that hold a list of entries.
    entries: BTreeSet<SymbolId>,
    kept: &'s BTreeSet<Key>,
    /// The innermost member of a statement list around the node being read,
    /// in the function being read: the statement whose own the node is.
    statement: Option<Key>,
    /// Whether the place whose value the node being read is, or is a part
    /// of, holds no text.
    quiet: bool,
    /// How many arguments of `super()` hold no text, in the class being read.
    of_super: usize,
    /// The strings asked about, in source order.
    asked: Vec<Span>,
    visited: u32,
    cancelled: &'s C,
    failure: Option<ProducerFailure>,
}

/// Whether `text`, the value of a literal the parser read, holds a letter.
///
/// A lone surrogate is no character, so the parser spells one, in a literal
/// that has any, as U+FFFD and four hexadecimal digits.
fn has_letter(text: &str, lone_surrogates: bool) -> bool {
    let mut characters = text.chars();
    while let Some(character) = characters.next() {
        if lone_surrogates && character == char::REPLACEMENT_CHARACTER {
            characters.nth(3);
        } else if character.is_alphabetic() {
            return true;
        }
    }
    false
}

/// Whether `element`, a part of a template between its values, holds a
/// letter.
fn element_has_letter(element: &TemplateElement<'_>) -> bool {
    let (text, lone_surrogates) = match &element.value.cooked {
        Some(cooked) => (cooked.as_str(), element.lone_surrogates),
        None => (element.value.raw.as_str(), false),
    };
    has_letter(text, lone_surrogates)
}

/// The object and the name of the property `expression` reads, when it is
/// spelled: `object.name` or `object['name']`.
fn property<'x, 'a>(expression: &'x Expression<'a>) -> Option<(&'x Expression<'a>, &'x str)> {
    match transparent(expression) {
        Expression::StaticMemberExpression(member) => {
            Some((&member.object, member.property.name.as_str()))
        }
        Expression::ComputedMemberExpression(member) => {
            static_string(&member.expression).map(|name| (&member.object, name))
        }
        _ => None,
    }
}

/// Whether `expression` is `import.meta`, or something under it.
fn of_import_meta(expression: &Expression<'_>) -> bool {
    let mut read = transparent(expression);
    while let Some((object, _)) = property(read) {
        read = transparent(object);
    }
    matches!(read, Expression::ImportMeta(_))
}

/// Whether `expression` is a variable or a property of one of `names`.
fn is_named(expression: &Expression<'_>, names: &[&str]) -> bool {
    let name = match transparent(expression) {
        Expression::Identifier(identifier) => Some(identifier.name.as_str()),
        other => property(other).map(|(_, name)| name),
    };
    name.is_some_and(|name| names.contains(&name))
}

/// Whether the value of `expression` is, or is made from, what is written in
/// it, as a branch of a condition or an operand is, so that the place it is
/// written in is the place of what is written there too.
fn hands_on(expression: &Expression<'_>) -> bool {
    matches!(
        expression,
        Expression::ArrayExpression(_)
            | Expression::AwaitExpression(_)
            | Expression::BinaryExpression(_)
            | Expression::CallExpression(_)
            | Expression::ChainExpression(_)
            | Expression::ComputedMemberExpression(_)
            | Expression::ConditionalExpression(_)
            | Expression::LogicalExpression(_)
            | Expression::ObjectExpression(_)
            | Expression::ParenthesizedExpression(_)
            | Expression::SequenceExpression(_)
            | Expression::StaticMemberExpression(_)
            | Expression::StringLiteral(_)
            | Expression::TSAsExpression(_)
            | Expression::TSNonNullExpression(_)
            | Expression::TSSatisfiesExpression(_)
            | Expression::TSTypeAssertion(_)
            | Expression::TaggedTemplateExpression(_)
            | Expression::TemplateLiteral(_)
    )
}

impl<C> Asker<'_, C>
where
    C: Fn() -> bool + ?Sized,
{
    fn live(&self) -> bool {
        self.failure.is_none()
    }

    /// The intrinsic `callee` names, if it names one.
    fn intrinsic(&self, callee: &Expression<'_>) -> Option<Intrinsic> {
        self.names
            .symbol(callee)
            .and_then(|symbol| self.intrinsics.get(symbol))
    }

    /// Whether `expression` is a function of a module whose functions take no
    /// text, or the module itself.
    fn is_silent(&self, expression: &Expression<'_>) -> bool {
        self.names
            .symbol(expression)
            .is_some_and(|symbol| self.silent.contains(&symbol))
    }

    /// Whether `append()` of `expression` takes a name and a value: it makes
    /// a list of entries, or is a variable or a property that holds one.
    fn takes_entries(&self, expression: &Expression<'_>) -> bool {
        self.names.makes_entries(expression)
            || self
                .names
                .symbol(expression)
                .is_some_and(|symbol| self.entries.contains(&symbol))
            || property(expression).is_some_and(|(_, name)| ENTRY_PROPERTIES.contains(&name))
    }

    /// Read `visit` as a place that holds text, or as one that holds none,
    /// whatever the place around it holds.
    fn at(&mut self, quiet: bool, visit: impl FnOnce(&mut Self)) {
        let around = std::mem::replace(&mut self.quiet, quiet);
        visit(self);
        self.quiet = around;
    }

    /// Read `visit` as code of its own, which no statement around it owns.
    fn afresh(&mut self, visit: impl FnOnce(&mut Self)) {
        let statement = self.statement.take();
        visit(self);
        self.statement = statement;
    }

    /// Ask about the string at `span`, unless the place it is written in
    /// holds no text or the statement whose own it is is kept.
    fn ask(&mut self, span: Span) {
        let kept = self
            .statement
            .is_some_and(|statement| self.kept.contains(&statement));
        if !self.quiet && !kept {
            self.asked.push(span);
        }
    }

    /// How many arguments of `call`, from the first, hold no text.
    fn quiet_arguments(&self, call: &CallExpression<'_>) -> usize {
        let callee = transparent(&call.callee);
        if matches!(callee, Expression::Super(_)) {
            return self.of_super;
        }
        if self.is_silent(callee) {
            return ALL;
        }
        if let Some(name) = self.names.global(callee) {
            if QUIET_CALLS.contains(&name) {
                return ALL;
            }
            if FIRST_QUIET_CALLS.contains(&name) {
                return 1;
            }
        }
        property(callee).map_or(0, |(object, name)| {
            self.quiet_arguments_of(call, object, name)
        })
    }

    /// How many arguments of `call`, of the method `name` of `object`, hold
    /// no text.
    fn quiet_arguments_of(
        &self,
        call: &CallExpression<'_>,
        object: &Expression<'_>,
        name: &str,
    ) -> usize {
        let owner = self.names.global(object);
        // `import.meta.glob()` and its kin take modules' names, and
        // `import.meta.hot` those and what a developer reads.
        if matches!(owner, Some("console" | "Intl"))
            || of_import_meta(object)
            || self.is_silent(object)
        {
            return ALL;
        }
        // A name, and the value of what it names.
        let named = |leading: usize| {
            let holds_none = call
                .arguments
                .get(leading - 1)
                .and_then(Argument::as_expression)
                .and_then(static_string)
                .is_some_and(quiet_attribute);
            if holds_none {
                ALL
            } else {
                leading
            }
        };
        match name {
            "append" if self.takes_entries(object) => 1,
            "assign" if owner == Some("location") => ALL,
            "define" | "whenDefined" if owner == Some("customElements") => 1,
            "setAttribute" => named(1),
            "setAttributeNS" => named(2),
            name if CLASS_LIST_METHODS.contains(&name) && is_named(object, &["classList"]) => ALL,
            name if QUIET_METHODS.contains(&name) => ALL,
            name if FIRST_QUIET_METHODS.contains(&name) => 1,
            _ => 0,
        }
    }

    /// How many arguments `callee` is constructed with, from the first, hold
    /// no text.
    fn quiet_construction(&self, callee: &Expression<'_>) -> usize {
        if let Some(name) = self.names.global(callee) {
            if QUIET_CONSTRUCTORS.contains(&name) {
                return ALL;
            }
            // The name of an event, before what it carries.
            if name.ends_with("Event") {
                return 1;
            }
        }
        match property(callee) {
            Some((object, _)) if self.names.global(object) == Some("Intl") => ALL,
            _ => 0,
        }
    }

    /// Whether `expression` is the global `String.raw`, whose value is the
    /// template it tags.
    fn is_raw(&self, expression: &Expression<'_>) -> bool {
        property(expression).is_some_and(|(object, name)| {
            name == "raw" && self.names.global(object) == Some("String")
        })
    }

    /// Read the arguments of a call: the first `quiet` of them as places
    /// that hold no text, and the rest as `rest` says of theirs.
    fn arguments(&mut self, arguments: &[Argument<'_>], quiet: usize, rest: bool) {
        for (index, argument) in arguments.iter().enumerate() {
            self.at(index < quiet || rest, |asker| {
                asker.visit_argument(argument);
            });
        }
    }

    /// Read the callee of a call: what a method is called on is a part of
    /// the value the call gives, unless the call only searches it.
    fn callee(&mut self, callee: &Expression<'_>) {
        let searched = property(callee).is_some_and(|(_, name)| SEARCHES.contains(&name));
        self.at(self.quiet || searched, |asker| {
            asker.visit_expression(callee);
        });
    }
}

/// Whether the attribute `name` holds no text: one of the list, a `data-`
/// attribute, or an `aria-` attribute that holds a state or names an element
/// rather than being told to a reader.
fn quiet_attribute(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    QUIET_ATTRIBUTES.contains(&name.as_str())
        || name.starts_with("data-")
        || (name.starts_with("aria-") && !shown_attribute(&name) && sink_attribute(&name).is_none())
}

/// Whether an assignment to `target` writes no text: a property of the list,
/// or one of a `style` or a `dataset`.
fn quiet_target(target: &AssignmentTarget<'_>) -> bool {
    let (object, name) = match target {
        AssignmentTarget::StaticMemberExpression(member) => {
            (&member.object, Some(member.property.name.as_str()))
        }
        AssignmentTarget::ComputedMemberExpression(member) => {
            (&member.object, static_string(&member.expression))
        }
        _ => return false,
    };
    name.is_some_and(|name| QUIET_PROPERTIES.contains(&name))
        || is_named(object, &["dataset", "style"])
}

impl<'a, C> Visit<'a> for Asker<'_, C>
where
    C: Fn() -> bool + ?Sized,
{
    fn enter_node(&mut self, _kind: AstKind<'a>) {
        self.visited = self.visited.wrapping_add(1);
        if self.visited.is_multiple_of(PROBE_INTERVAL) && self.live() && (self.cancelled)() {
            self.failure = Some(ProducerFailure::Cancelled);
        }
    }

    // A module's name, an import's attributes, and a directive hold no text.
    fn visit_import_declaration(&mut self, _import: &ImportDeclaration<'a>) {}

    fn visit_export_all_declaration(&mut self, _export: &ExportAllDeclaration<'a>) {}

    fn visit_export_named_declaration(&mut self, export: &ExportNamedDeclaration<'a>) {
        if let Some(declaration) = &export.declaration {
            self.visit_declaration(declaration);
        }
    }

    fn visit_import_expression(&mut self, import: &ImportExpression<'a>) {
        self.at(true, |asker| walk::walk_import_expression(asker, import));
    }

    fn visit_directive(&mut self, _directive: &Directive<'a>) {}

    fn visit_ts_type(&mut self, _type: &TSType<'a>) {}

    fn visit_ts_import_equals_declaration(&mut self, _import: &TSImportEqualsDeclaration<'a>) {}

    fn visit_ts_module_declaration(&mut self, module: &TSModuleDeclaration<'a>) {
        if let Some(body) = &module.body {
            self.visit_ts_module_declaration_body(body);
        }
    }

    fn visit_ts_enum_member(&mut self, member: &TSEnumMember<'a>) {
        if let Some(initializer) = &member.initializer {
            self.visit_expression(initializer);
        }
    }

    fn visit_statements(&mut self, statements: &ArenaVec<'a, Statement<'a>>) {
        for statement in statements {
            if !self.live() {
                return;
            }
            let around = self.statement.replace(key(statement.span()));
            self.visit_statement(statement);
            self.statement = around;
        }
    }

    fn visit_function(&mut self, function: &Function<'a>, flags: ScopeFlags) {
        self.afresh(|asker| walk::walk_function(asker, function, flags));
    }

    fn visit_arrow_function_expression(&mut self, arrow: &ArrowFunctionExpression<'a>) {
        self.afresh(|asker| walk::walk_arrow_function_expression(asker, arrow));
    }

    fn visit_class(&mut self, class: &Class<'a>) {
        let of_super = class
            .super_class
            .as_ref()
            .map_or(0, |base| self.quiet_construction(base));
        let around = std::mem::replace(&mut self.of_super, of_super);
        self.afresh(|asker| walk::walk_class(asker, class));
        self.of_super = around;
    }

    // The place an expression is written in is a place of its own unless its
    // value is made from what is written in it.
    fn visit_expression(&mut self, expression: &Expression<'a>) {
        if hands_on(expression) {
            walk::walk_expression(self, expression);
        } else {
            self.at(false, |asker| walk::walk_expression(asker, expression));
        }
    }

    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        if !self.live() {
            return;
        }
        match self.intrinsic(&call.callee) {
            // All it holds is kept as written, for the reason it gives.
            Some(Intrinsic::NoIntent) => return,
            // Its message is decided, and not what chooses the message. A
            // string among the values it is shown with is not either: the
            // message is translated around it.
            Some(Intrinsic::Intent | Intrinsic::IntentNodes) => {
                self.arguments(&call.arguments, 1, self.quiet);
                return;
            }
            _ => {}
        }
        let quiet = self.quiet_arguments(call);
        let made = property(&call.callee).is_some_and(|(_, name)| COMPOSITIONS.contains(&name));
        self.callee(&call.callee);
        self.arguments(&call.arguments, quiet, self.quiet && made);
    }

    fn visit_new_expression(&mut self, new: &NewExpression<'a>) {
        if !self.live() {
            return;
        }
        let quiet = self.quiet_construction(&new.callee);
        self.visit_expression(&new.callee);
        self.arguments(&new.arguments, quiet, false);
    }

    fn visit_tagged_template_expression(&mut self, tagged: &TaggedTemplateExpression<'a>) {
        self.at(self.quiet && self.is_raw(&tagged.tag), |asker| {
            walk::walk_tagged_template_expression(asker, tagged);
        });
    }

    fn visit_binary_expression(&mut self, binary: &BinaryExpression<'a>) {
        let operator = binary.operator;
        let compares = operator.is_equality() || operator.is_compare() || operator.is_in();
        self.at(self.quiet || compares, |asker| {
            walk::walk_binary_expression(asker, binary);
        });
    }

    fn visit_switch_case(&mut self, case: &SwitchCase<'a>) {
        if let Some(test) = &case.test {
            self.at(true, |asker| asker.visit_expression(test));
        }
        self.visit_statements(&case.consequent);
    }

    fn visit_property_key(&mut self, property: &PropertyKey<'a>) {
        self.at(true, |asker| walk::walk_property_key(asker, property));
    }

    fn visit_computed_member_expression(&mut self, member: &ComputedMemberExpression<'a>) {
        self.visit_expression(&member.object);
        self.at(true, |asker| asker.visit_expression(&member.expression));
    }

    fn visit_assignment_expression(&mut self, assignment: &AssignmentExpression<'a>) {
        self.visit_assignment_target(&assignment.left);
        self.at(quiet_target(&assignment.left), |asker| {
            asker.visit_expression(&assignment.right);
        });
    }

    fn visit_string_literal(&mut self, literal: &StringLiteral<'a>) {
        if has_letter(&literal.value, literal.lone_surrogates) {
            self.ask(literal.span);
        }
    }

    fn visit_template_literal(&mut self, template: &TemplateLiteral<'a>) {
        if template.quasis.iter().any(element_has_letter) {
            self.ask(template.span);
        }
        for expression in &template.expressions {
            self.visit_expression(expression);
        }
    }
}

#[cfg(test)]
mod tests {
    use intlify_authoring::Detail;
    use oxc_allocator::Allocator;

    use super::*;
    use crate::analysis::analyze_unit;
    use crate::grammar::Grammar;
    use crate::limits::tests::generous;
    use crate::test_support::{
        admit, context, nodes_profile, parse, reporter, NODES_PRELUDE, UNIT,
    };
    use crate::workspace::JsAnalysisWorkspace;

    /// What the unit of `body` reports: each detail, and the source it
    /// points at.
    fn reported(body: &str) -> Vec<(String, String)> {
        let text = format!("{NODES_PRELUDE}{body}\n");
        let units = admit(&[(UNIT, Grammar::JsModule, text.as_bytes())]);
        let analysis = analyze_unit(
            &context(),
            &nodes_profile().with_text_check(true),
            &units[0],
            &generous(),
            &mut JsAnalysisWorkspace::new(),
        )
        .expect("the analysis runs");
        analysis
            .diagnostics()
            .iter()
            .map(|diagnostic| {
                let range = diagnostic
                    .location()
                    .range()
                    .expect("a record points into the unit");
                let at = |offset| usize::try_from(offset).expect("a small unit");
                (
                    diagnostic.detail().map_or("", Detail::as_str).to_owned(),
                    text[at(range.start())..at(range.end())].to_owned(),
                )
            })
            .collect()
    }

    /// The strings the unit of `body` asks about, and reports nothing else.
    fn asked(body: &str) -> Vec<String> {
        reported(body)
            .into_iter()
            .map(|(detail, asked)| {
                assert_eq!(detail, "text-undecided", "{body}");
                asked
            })
            .collect()
    }

    #[test]
    fn a_probe_asking_to_stop_stops_the_walk() {
        // Each empty statement is a node the walk enters, so it reaches a
        // probe long before the end.
        let text = ";".repeat(2048);
        let arena = Allocator::default();
        let parsed = parse(&arena, &text, Grammar::JsModule);
        let known = Known {
            profile: &nodes_profile(),
            intrinsics: &IntrinsicSymbols::default(),
            decided: Vec::new(),
            kept: BTreeSet::new(),
        };
        let stopped = ask(&parsed, known, 1, &mut reporter(&text), &|| true);
        assert_eq!(stopped.err(), Some(ProducerFailure::Cancelled));
    }

    #[test]
    fn a_string_an_element_of_a_message_is_made_with_is_asked_about() {
        assert_eq!(
            asked(
                "const make = (label, children) => [label, children]\n\
                 export const show = (name) => intentNodes(\n  \
                 '{#b}Hi{/b} {$name}',\n  \
                 { b: (children) => make('Shown', children) },\n  \
                 { name: name ?? 'Nobody' },\n)"
            ),
            ["'Shown'", "'Nobody'"]
        );
    }

    #[test]
    fn a_message_that_stops_is_not_asked_about_too() {
        // The record points at one of the two strings, and says what to do
        // about both.
        for call in [
            "intent(x ? 'One' : 'Other')",
            "intentNodes(x ? 'One' : 'Other', {})",
        ] {
            let found = reported(&format!("export const show = (x) => {call}"));
            assert_eq!(
                found,
                [("conditional-selection".to_owned(), "'One'".to_owned())],
                "{call}"
            );
        }
    }

    #[test]
    fn a_string_beside_a_message_is_asked_about_as_the_place_around_it_says() {
        // The message is compared here, and so is its value.
        assert_eq!(
            asked("export const same = (x) => x === intent('{$a}', { a: 'b' })"),
            Vec::<String>::new()
        );
        // The reason of what is kept as written is for a developer.
        assert_eq!(
            asked("export const brand = noIntent('Acme', 'The brand')"),
            Vec::<String>::new()
        );
    }

    #[test]
    fn an_attribute_holds_no_text_by_its_name_in_any_case() {
        for name in [
            "class",
            "HREF",
            "data-label",
            "Data-X",
            "aria-hidden",
            "aria-labelledby",
        ] {
            assert!(quiet_attribute(name), "{name}");
        }
        for name in [
            "title",
            "aria-label",
            "ARIA-Description",
            "aria-valuetext",
            "value",
            "x-label",
        ] {
            assert!(!quiet_attribute(name), "{name}");
        }
    }

    #[test]
    fn a_letter_of_any_script_is_a_letter() {
        for text in ["a", "É", "保存", "4 а"] {
            assert!(has_letter(text, false), "{text}");
        }
        for text in ["", " ", "123", "×", "…", "—", "\u{FFFD}"] {
            assert!(!has_letter(text, false), "{text:?}");
        }
    }

    #[test]
    fn the_digits_that_spell_a_lone_surrogate_are_no_letters() {
        for text in ["\u{FFFD}d800", "\u{FFFD}fffd", "1\u{FFFD}d800\u{FFFD}dbff"] {
            assert!(!has_letter(text, true), "{text:?}");
        }
        for text in [
            "\u{FFFD}d800a",
            "a\u{FFFD}d800",
            "\u{FFFD}d800 \u{FFFD}dbff É",
        ] {
            assert!(has_letter(text, true), "{text:?}");
        }
        // They are letters in a literal that has none.
        assert!(has_letter("\u{FFFD}d800", false));
    }
}
