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
//! Most of the strings left are names all the same: a mode, a key, a class, a
//! color, a path. One that reads as a name, which is in ASCII, with no space
//! and no capital to begin it, is not asked about. Where such a string is a
//! text after all, nothing here says so, so where each of them is, is told
//! apart from what is asked about.
//!
//! A string that is markup, or a template or a sum of them that is, is read as
//! what a reader sees of it: each text in it is asked about, whatever it reads
//! as, and it is not asked about itself, as one with no text in it, such as
//! `<div class="card"></div>`, needs no deciding. What is put in an attribute
//! that may hold a text, as in `<my-tip text="${…}">`, is asked about as it is
//! anywhere else. `noIntent()` around markup decides about the values put in
//! it, and not about the text written in it.
//!
//! A unit of data may hold more strings than are any use to list. Past a
//! bound, or the records that all else reported leaves, one record at the
//! end stands for the rest. So the strings are warned of last: what is
//! reported besides never lacks a record for them, no unit that has a record
//! left fails for what it is asked about, and nothing is left out without a
//! word.

use std::collections::{BTreeMap, BTreeSet};

use intlify_authoring::{ByteRange, ReasonFamily};
use oxc_allocator::Vec as ArenaVec;
use oxc_ast::ast::{
    Argument, ArrowFunctionExpression, AssignmentExpression, AssignmentTarget, BinaryExpression,
    BinaryOperator, BindingIdentifier, BindingPattern, CallExpression, Class,
    ComputedMemberExpression, Directive, ExportAllDeclaration, ExportNamedDeclaration, Expression,
    Function, ImportDeclaration, ImportDeclarationSpecifier, ImportExpression, NewExpression,
    PropertyKey, Statement, StringLiteral, SwitchCase, TSEnumMember, TSImportEqualsDeclaration,
    TSModuleDeclaration, TSType, TaggedTemplateExpression, TemplateLiteral, VariableDeclarator,
};
use oxc_ast::AstKind;
use oxc_ast_visit::{walk, Visit};
use oxc_semantic::{IsGlobalReference, ScopeFlags, Scoping, SymbolId};
use oxc_span::{GetSpan, Span};

use crate::binding::{Intrinsic, IntrinsicSymbols};
use crate::detail;
use crate::explicit::PROBE_INTERVAL;
use crate::limits::JsAuthoringLimits;
use crate::markup::written::{Reading, Seen, Spelling, WrittenMarkup};
use crate::metadata::{key, Key};
use crate::parse::Parsed;
use crate::producer::failure::ProducerFailure;
use crate::producer::record::{Covered, Keeps, KeptStrings, KeptText, Unasked};
use crate::producer::report::Reporter;
use crate::profile::JsAuthoringProfile;
use crate::span::{Ranges, SpanReporter};
use crate::syntax::{element_has_letter, has_letter, is_imported, static_string, transparent};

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
pub(crate) const SEARCHES: [&str; 7] = [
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
pub(crate) const COMPOSITIONS: [&str; 6] = [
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
const QUIET_CONSTRUCTORS: [&str; 19] = [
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
    "SharedWorker",
    "SyntaxError",
    "TypeError",
    "URIError",
    "URL",
    "URLSearchParams",
    "WebSocket",
    "Worker",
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
const QUIET_PROPERTIES: [&str; 17] = [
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
    "sandbox",
    "src",
    "srcset",
    "style",
    "target",
    "type",
];

/// The attributes whose value holds no text.
const QUIET_ATTRIBUTES: [&str; 20] = [
    "action",
    "class",
    "d",
    "dir",
    "for",
    "href",
    "id",
    "lang",
    "method",
    "name",
    "points",
    "rel",
    "role",
    "sandbox",
    "src",
    "srcset",
    "style",
    "target",
    "transform",
    "type",
];

/// The `aria-` attributes whose value holds no text: a state, a number, a key
/// to press, or the element it names. Any other is told to a reader, or is one
/// of these or of those misspelt.
const QUIET_ARIA: [&str; 44] = [
    "aria-activedescendant",
    "aria-atomic",
    "aria-autocomplete",
    "aria-busy",
    "aria-checked",
    "aria-colcount",
    "aria-colindex",
    "aria-colspan",
    "aria-controls",
    "aria-current",
    "aria-describedby",
    "aria-details",
    "aria-disabled",
    "aria-dropeffect",
    "aria-errormessage",
    "aria-expanded",
    "aria-flowto",
    "aria-grabbed",
    "aria-haspopup",
    "aria-hidden",
    "aria-invalid",
    "aria-keyshortcuts",
    "aria-labelledby",
    "aria-level",
    "aria-live",
    "aria-modal",
    "aria-multiline",
    "aria-multiselectable",
    "aria-orientation",
    "aria-owns",
    "aria-posinset",
    "aria-pressed",
    "aria-readonly",
    "aria-relevant",
    "aria-required",
    "aria-rowcount",
    "aria-rowindex",
    "aria-rowspan",
    "aria-selected",
    "aria-setsize",
    "aria-sort",
    "aria-valuemax",
    "aria-valuemin",
    "aria-valuenow",
];

/// What is known of a unit before its strings are asked about.
#[derive(Debug)]
pub(crate) struct Known<'k> {
    pub(crate) profile: &'k JsAuthoringProfile,
    pub(crate) intrinsics: &'k IntrinsicSymbols,
    /// The ranges of the unit's declarations.
    pub(crate) declared: Vec<(u64, u64)>,
    /// Those of what it already reports, where a string needs no asking about,
    /// as its author is told of what holds it; but for what is said of markup,
    /// whose strings are asked about.
    pub(crate) reported: Vec<(u64, u64)>,
    /// Where each string is that is written as markup, or in it, to a place
    /// that shows it, which has said what is to be localized of it.
    pub(crate) shown: &'k BTreeSet<Key>,
    /// Where each of them is of which it has reported some, as nothing
    /// localizes that.
    pub(crate) left: &'k BTreeSet<Key>,
    /// Each value written to a place that shows it as text, whatever it reads
    /// as.
    pub(crate) plain: &'k BTreeSet<Key>,
    /// The text of the unit.
    pub(crate) text: &'k str,
    pub(crate) limits: &'k JsAuthoringLimits,
    /// The statements an annotation marks with `noIntent`, each with the
    /// reason.
    pub(crate) kept: BTreeMap<Key, String>,
}

/// What is asked about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Asked {
    /// A string or a template.
    String,
    /// A text in markup.
    Text,
}

/// The strings of one unit that nothing decides about, in source order, not
/// warned of yet.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Undecided {
    /// Those listed one by one.
    each: Vec<(Span, Asked)>,
    /// From the first of the others to the last, where there are any.
    others: Option<Span>,
}

impl Undecided {
    /// The strings at `asked`, in any order, `listed` of them one by one at
    /// most.
    fn new(mut asked: Vec<(Span, Asked)>, listed: u64) -> Self {
        asked.sort_by_key(|(span, _)| *span);
        let listed = listed as usize;
        let others = around(asked.iter().skip(listed).map(|(span, _)| *span));
        asked.truncate(listed);
        Self {
            each: asked,
            others,
        }
    }

    /// Whether there are none.
    pub(crate) fn is_empty(&self) -> bool {
        self.each.is_empty() && self.others.is_none()
    }

    /// Warn of them with the records `reporter` has left, one of which
    /// stands for those not listed, where there are any. With none left, it
    /// fails rather than leave them out without a word.
    pub(crate) fn warn(&self, reporter: &mut Reporter) -> Result<(), ProducerFailure> {
        let room = reporter.room() as usize;
        let records = self.each.len() + usize::from(self.others.is_some());
        let listed = if records <= room {
            self.each.len()
        } else {
            self.each.len().min(room.saturating_sub(1))
        };
        let family = ReasonFamily::AuthoringFormUnsupported;
        let (each, left) = self.each.split_at(listed);
        for (span, asked) in each {
            let reason = match asked {
                Asked::String => detail::text_undecided(),
                Asked::Text => detail::markup_text_undecided(),
            };
            reporter.warn(family, reason, *span)?;
        }
        let left = left.iter().map(|(span, _)| *span);
        if let Some(rest) = around(left.chain(self.others)) {
            reporter.warn(family, detail::text_undecided_rest(), rest)?;
        }
        Ok(())
    }
}

/// From the first of `spans`, which are in source order, to the end of them
/// all, if there are any.
fn around(mut spans: impl Iterator<Item = Span>) -> Option<Span> {
    let first = spans.next()?;
    Some(spans.fold(first, |all, span| {
        Span::new(all.start, all.end.max(span.end))
    }))
}

/// The strings of one unit that hold a letter, but for those that are
/// messages, or no text where they are written.
#[derive(Debug, Default)]
pub(crate) struct Strings {
    /// Those nothing decides about, to ask about.
    pub(crate) undecided: Undecided,
    /// Those that nothing decides about and that are not asked about.
    pub(crate) unasked: Unasked,
    /// Those that nothing decides about in a value the unit reports.
    pub(crate) covered: Covered,
    /// What the annotations and the calls of `noIntent()` keep.
    pub(crate) kept: Keeps,
}

/// Find the strings of the unit that nothing decides about, when the profile
/// asks about them, to warn of `listed` of them one by one at most, and what
/// the annotations and the calls of `noIntent()` keep.
pub(crate) fn ask<C>(
    parsed: &Parsed<'_>,
    known: Known<'_>,
    listed: u64,
    reporter: &Reporter,
    cancelled: &C,
) -> Result<Strings, ProducerFailure>
where
    C: Fn() -> bool + ?Sized,
{
    let names = Names(parsed.semantic.scoping());
    let mut variables = Variables {
        names,
        profile: known.profile,
        silent: imported_silent(parsed, known.profile),
        entries: BTreeSet::new(),
    };
    variables.visit_program(parsed.program);
    let mut asker = Asker {
        names,
        profile: known.profile,
        intrinsics: known.intrinsics,
        silent: variables.silent,
        entries: variables.entries,
        kept: &known.kept,
        shown: known.shown,
        left: known.left,
        plain: known.plain,
        text: known.text,
        limits: known.limits,
        statement: None,
        quiet: false,
        of_super: 0,
        keeping: None,
        part: false,
        asked: Vec::new(),
        names_read: Vec::new(),
        markup: Vec::new(),
        no_markup: BTreeSet::new(),
        translate: Vec::new(),
        strings: BTreeMap::new(),
        texts: Vec::new(),
        visited: 0,
        cancelled,
        failure: None,
    };
    asker.visit_program(parsed.program);
    if let Some(failure) = asker.failure {
        return Err(failure);
    }
    let declared = Ranges::new(known.declared.clone());
    let decided = Ranges::new([known.declared, known.reported].concat());
    let is_reported = |span: Span| decided.hold(span) || known.left.contains(&key(span));
    let is_alone = |span: Span| !is_reported(span);
    let is_covered = |span: Span| is_reported(span) && !declared.hold(span);
    let strings = known.kept.iter().map(|(statement, reason)| {
        let spans = asker.strings.get(statement).map_or(&[][..], Vec::as_slice);
        Ok(KeptStrings {
            source: reporter.source().clone(),
            strings: ranges(spans, is_alone, reporter)?,
            covered: ranges(spans, is_covered, reporter)?,
            reason: reason.as_str().into(),
        })
    });
    let strings = strings.collect::<Result<_, ProducerFailure>>()?;
    asker.texts.sort_by_key(|kept| kept.string);
    let texts = asker
        .texts
        .into_iter()
        .filter(|kept| is_alone(kept.string))
        .map(|kept| {
            Ok(KeptText {
                text: kept.text,
                source: reporter.source().clone(),
                range: reporter.range(kept.by.unwrap_or(kept.string))?,
            })
        })
        .collect::<Result<_, ProducerFailure>>()?;
    let kept = Keeps {
        strings,
        texts,
        translate: ranges(&asker.translate, is_alone, reporter)?,
    };
    if !known.profile.asks() {
        return Ok(Strings {
            kept,
            ..Strings::default()
        });
    }
    let unasked = Unasked {
        names: ranges(&asker.names_read, is_alone, reporter)?,
        markup: ranges(&asker.markup, is_alone, reporter)?,
    };
    let mut asked = asker.asked;
    let spans: Vec<Span> = asked.iter().map(|(span, _)| *span).collect();
    let others = [asker.names_read, asker.markup].concat();
    let covered = Covered {
        asked: ranges(&spans, is_covered, reporter)?,
        others: ranges(&others, is_covered, reporter)?,
    };
    asked.retain(|(span, _)| is_alone(*span));
    Ok(Strings {
        undecided: Undecided::new(asked, listed),
        unasked,
        covered,
        kept,
    })
}

/// The range of each of `spans` that `is_one` is true of, in source order.
fn ranges(
    spans: &[Span],
    is_one: impl Fn(Span) -> bool,
    reporter: &Reporter,
) -> Result<Box<[ByteRange]>, ProducerFailure> {
    let spans = spans.iter().copied();
    let mut spans: Vec<Span> = spans.filter(|span| is_one(*span)).collect();
    spans.sort_unstable();
    let ranges = spans.into_iter().map(|span| reporter.range(span));
    ranges.collect()
}

/// The bindings the unit imports from a module whose functions take no text,
/// but for one by the name of an intrinsic, which is no function of that.
fn imported_silent(parsed: &Parsed<'_>, profile: &JsAuthoringProfile) -> BTreeSet<SymbolId> {
    let scoping = parsed.semantic.scoping();
    parsed
        .program
        .body
        .iter()
        .filter_map(|statement| match statement {
            Statement::ImportDeclaration(import) if profile.is_silent(&import.source.value) => {
                import.specifiers.as_ref()
            }
            _ => None,
        })
        .flatten()
        .filter(|specifier| {
            let ImportDeclarationSpecifier::ImportSpecifier(named) = specifier else {
                return true;
            };
            !profile.names_intrinsic(&named.imported.name())
        })
        .filter_map(|specifier| specifier.local().symbol_id.get())
        .filter(|symbol| is_imported(*symbol, scoping))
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

    /// The global `expression` names, by its name or as a property of the
    /// global object.
    fn global<'x>(self, expression: &'x Expression<'_>) -> Option<&'x str> {
        if let Expression::Identifier(identifier) = transparent(expression) {
            return identifier
                .is_global_reference(self.0)
                .then_some(identifier.name.as_str());
        }
        let (object, name) = property(expression)?;
        self.global(object)
            .is_some_and(|object| GLOBAL_OBJECTS.contains(&object))
            .then_some(name)
    }

    /// The variable `identifier` binds, unless another value is given to it.
    fn for_good(self, identifier: &BindingIdentifier<'_>) -> Option<SymbolId> {
        let symbol = identifier.symbol_id.get()?;
        (!self.0.symbol_is_mutated(symbol)).then_some(symbol)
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

    /// Keep the variables `pattern` binds, for good, to a module whose
    /// functions take no text, or to a member of it, but for one by the name of
    /// an intrinsic. A default may be bound in the place of a member, and a
    /// module is no list, whose items a pattern may bind too.
    fn bind_silent(&mut self, pattern: &BindingPattern<'_>) {
        match pattern {
            BindingPattern::BindingIdentifier(identifier) => {
                self.silent.extend(self.names.for_good(identifier));
            }
            BindingPattern::ObjectPattern(object) => {
                for property in &object.properties {
                    let name = property.key.static_name();
                    if !name.is_some_and(|name| self.profile.names_intrinsic(&name)) {
                        self.bind_silent(&property.value);
                    }
                }
                if let Some(rest) = &object.rest {
                    self.bind_silent(&rest.argument);
                }
            }
            BindingPattern::ArrayPattern(_) | BindingPattern::AssignmentPattern(_) => {}
        }
    }
}

impl<'a> Visit<'a> for Variables<'_> {
    fn visit_variable_declarator(&mut self, declarator: &VariableDeclarator<'a>) {
        if let Some(init) = &declarator.init {
            if self.imports_silent(init) {
                self.bind_silent(&declarator.id);
            } else if let BindingPattern::BindingIdentifier(identifier) = &declarator.id {
                if self.names.makes_entries(init) {
                    self.entries.extend(self.names.for_good(identifier));
                }
            }
        }
        walk::walk_variable_declarator(self, declarator);
    }

    fn visit_ts_type(&mut self, _type: &TSType<'a>) {}
}

struct Asker<'s, C: ?Sized> {
    names: Names<'s>,
    profile: &'s JsAuthoringProfile,
    intrinsics: &'s IntrinsicSymbols,
    /// The bindings of the modules whose functions take no text.
    silent: BTreeSet<SymbolId>,
    /// The variables that hold a list of entries.
    entries: BTreeSet<SymbolId>,
    kept: &'s BTreeMap<Key, String>,
    /// The strings written as markup to a place that shows it.
    shown: &'s BTreeSet<Key>,
    /// Those of them of which the place has reported some.
    left: &'s BTreeSet<Key>,
    /// The values written to a place that shows them as text.
    plain: &'s BTreeSet<Key>,
    /// The text of the unit.
    text: &'s str,
    limits: &'s JsAuthoringLimits,
    /// The innermost member of a statement list around the node being read,
    /// in the function being read: the statement whose own the node is.
    statement: Option<Key>,
    /// Whether the place whose value the node being read is, or is a part
    /// of, holds no text.
    quiet: bool,
    /// How many arguments of `super()` hold no text, in the class being read.
    of_super: usize,
    /// The call of `noIntent()` that keeps the value the node being read is
    /// in, if one does.
    keeping: Option<Span>,
    /// Whether a string there is a part of a text, or of what makes the
    /// value `noIntent()` keeps, rather than a whole text that is kept.
    part: bool,
    /// The strings asked about, and the texts in markup.
    asked: Vec<(Span, Asked)>,
    /// The strings that read as names, which are not.
    names_read: Vec<Span>,
    /// The strings read as markup, the texts in which are asked about.
    markup: Vec<Span>,
    /// What was read already, by itself or in another, that is no markup.
    no_markup: BTreeSet<Key>,
    /// The texts in markup that an element marked `translate="no"` keeps.
    translate: Vec<Span>,
    /// The strings of each statement that is kept, in source order.
    strings: BTreeMap<Key, Vec<Span>>,
    /// Each whole text that is kept, in source order.
    texts: Vec<Whole>,
    visited: u32,
    cancelled: &'s C,
    failure: Option<ProducerFailure>,
}

/// A whole text that is kept.
struct Whole {
    string: Span,
    /// The call of `noIntent()` that keeps it, unless an annotation does.
    by: Option<Span>,
    text: Box<str>,
}

/// Whether `text`, the characters of a string, holds a `<` that a name, or a
/// `/` and a name, comes after, as `<b>`, `</li>` and `<unknown>` do.
pub(crate) fn has_tag(text: impl Iterator<Item = char>) -> bool {
    let mut text = text.peekable();
    while let Some(character) = text.next() {
        if character == '<' {
            text.next_if_eq(&'/');
            if text.peek().is_some_and(char::is_ascii_alphabetic) {
                return true;
            }
        }
    }
    false
}

/// What a text may have before the capital that begins it: `(None)`, `[Draft]`,
/// `**You**`. A color, a path, or a name of code has another sign before one.
const OPENING: [char; 3] = ['(', '[', '*'];

/// Whether a string that is no markup reads as a name, such as a mode, a key
/// or a class, rather than as a text, such as `<unknown>`: it is in ASCII, with
/// no space and no tag in it, and no capital begins it, whatever of
/// [`OPENING`] is before that. Its `parts` are all of it, or those of a
/// template between its values, which are read as the one string they make
/// without them.
fn reads_as_a_name<'t>(parts: impl Iterator<Item = &'t str> + Clone) -> bool {
    let text = parts.flat_map(str::chars);
    let begins = text.clone().find(|character| !OPENING.contains(character));
    !begins.is_some_and(|first| first.is_ascii_uppercase())
        && text
            .clone()
            .all(|character| character.is_ascii() && !character.is_whitespace())
        && !has_tag(text)
}

/// The object and the name of the property `expression` reads, when it is
/// spelled: `object.name` or `object['name']`.
pub(crate) fn property<'x, 'a>(
    expression: &'x Expression<'a>,
) -> Option<(&'x Expression<'a>, &'x str)> {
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

/// Whether `expression` adds, or joins, two operands.
fn is_sum(expression: &Expression<'_>) -> bool {
    matches!(
        expression,
        Expression::BinaryExpression(sum) if sum.operator == BinaryOperator::Addition
    )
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

    /// Read `visit` as what a text is made of, where `joined`, rather than as
    /// texts of their own.
    fn within(&mut self, joined: bool, visit: impl FnOnce(&mut Self)) {
        let around = self.part;
        self.part |= joined;
        visit(self);
        self.part = around;
    }

    /// Read `visit` as code of its own, which no statement around it owns,
    /// and whose texts are no part of one made around it, but for what
    /// `noIntent()` keeps.
    fn afresh(&mut self, visit: impl FnOnce(&mut Self)) {
        let around = (self.statement.take(), self.part);
        self.part &= self.keeping.is_some();
        visit(self);
        (self.statement, self.part) = around;
    }

    /// Whether the string at `span` is written as markup to a place that shows
    /// it, and nothing of it is left that the place has reported.
    fn is_said(&self, span: Span) -> bool {
        let string = key(span);
        self.shown.contains(&string) && !self.left.contains(&string)
    }

    /// Ask about the string at `span`, which is `text` when it joins no
    /// value, unless the place it is written in holds no text or has said what
    /// is to be localized of it, `noIntent()` keeps it, or the statement whose
    /// own it is is kept, or it is a `name` as it reads.
    fn ask(&mut self, span: Span, text: Option<&str>, name: bool) {
        if self.quiet || self.is_said(span) {
            return;
        }
        let statement = self
            .statement
            .filter(|statement| self.kept.contains_key(statement));
        let by = self.keeping;
        if (by.is_some() || statement.is_some()) && !self.part {
            self.texts.extend(text.map(|text| Whole {
                string: span,
                by,
                text: text.into(),
            }));
        }
        if by.is_some() {
            return;
        }
        match statement {
            Some(statement) => self.strings.entry(statement).or_default().push(span),
            None if name => self.names_read.push(span),
            None => self.asked.push((span, Asked::String)),
        }
    }

    /// What is joined by `expression`, a sum, in order.
    fn joined<'x, 'a>(expression: &'x Expression<'a>) -> Vec<&'x Expression<'a>> {
        let mut first = expression;
        let mut joined = Vec::new();
        while let Expression::BinaryExpression(sum) = transparent(first) {
            if sum.operator != BinaryOperator::Addition {
                break;
            }
            joined.push(&sum.right);
            first = &sum.left;
        }
        joined.push(first);
        joined.reverse();
        joined
    }

    /// What `expression` writes, when it is markup and is read as that: it is
    /// a string, a template or a sum that has a tag in it, where a text is
    /// shown or its place is not known to show none, and no annotation keeps
    /// it.
    fn markup_of<'x, 'a>(
        &mut self,
        expression: &'x Expression<'a>,
    ) -> Option<WrittenMarkup<'x, 'a>> {
        let is_kept = |statement| self.kept.contains_key(&statement);
        if self.quiet || self.statement.is_some_and(is_kept) {
            return None;
        }
        // What is in a text that was read is no markup either, but for a
        // string by itself, which may start with a tag there.
        let is_string = matches!(expression, Expression::StringLiteral(_));
        if !is_string && self.no_markup.contains(&key(expression.span())) {
            return None;
        }
        if self
            .keeping
            .is_some_and(|call| self.plain.contains(&key(call)))
        {
            return None;
        }
        let reading = Reading {
            source: self.text,
            limits: self.limits,
            is_raw: &|tag| self.is_raw(tag),
        };
        let has_tag = &mut |text: &str| text.contains('<');
        let written = match expression {
            Expression::TaggedTemplateExpression(tagged) if !self.is_raw(&tagged.tag) => {
                if !reading.template_spells(&tagged.quasi, false, has_tag) {
                    return None;
                }
                WrittenMarkup::of_template(&tagged.quasi, &reading)
            }
            Expression::StringLiteral(_)
            | Expression::TemplateLiteral(_)
            | Expression::TaggedTemplateExpression(_)
            | Expression::BinaryExpression(_)
                if reading.spells_any(expression, has_tag) =>
            {
                WrittenMarkup::of(expression, &reading)?
            }
            _ => return None,
        };
        if written.is_markup() {
            return Some(written);
        }
        self.no_markup.extend(written.written().map(key));
        None
    }

    /// Ask about each text in `written`, unless the place it is written to
    /// has said what is to be localized of it, and about what is written in
    /// the values and the conditions of it, or in an attribute that may hold a
    /// text.
    fn markup(&mut self, written: &WrittenMarkup<'_, '_>) {
        let seen = written.seen(&|value| self.is_explicit(value), &quiet_attribute);
        self.seen(written, &seen);
    }

    /// Ask about what a reader sees of `written`, as [`Self::markup`] does.
    fn seen(&mut self, written: &WrittenMarkup<'_, '_>, seen: &Seen<'_, '_>) {
        self.translate.extend(&seen.kept);
        let is_shown = written
            .strings()
            .any(|string| self.shown.contains(&key(string)));
        if !is_shown {
            self.asked
                .extend(seen.texts.iter().map(|text| (*text, Asked::Text)));
        }
        if self.keeping.is_none() {
            let left = self.left;
            let strings = written.strings();
            self.markup
                .extend(strings.filter(|string| !is_shown || left.contains(&key(*string))));
        }
        self.within(true, |asker| {
            for string in &seen.strings {
                match *string {
                    Spelling::String(literal) => asker.visit_string_literal(literal),
                    Spelling::Template(template, raw) => asker.ask_of(template, raw),
                }
            }
        });
        let keeping = self.keeping;
        let alone: BTreeSet<Key> = seen.values.iter().map(|value| key(value.span())).collect();
        for (index, value) in written.values().enumerate() {
            // What a tag gives an attribute that a reader is told is a text,
            // whatever word it is.
            let is_alone = alone.contains(&key(value.span()));
            if let Some(given) = is_alone.then(|| self.written(value)).flatten() {
                let seen = given.told(&|value| self.is_explicit(value));
                self.keeping = keeping;
                self.seen(&given, &seen);
                continue;
            }
            // `noIntent()` decides about the values themselves, and not about
            // what is written to make those a reader is told.
            self.keeping = keeping.filter(|_| seen.may_show(index));
            self.at(!seen.shows(index) && !seen.may_show(index), |asker| {
                asker.within(true, |asker| asker.visit_expression(value));
            });
        }
        self.keeping = None;
        for condition in written.conditions() {
            self.visit_expression(condition);
        }
        self.keeping = keeping;
    }

    /// What `expression` writes, if that is a string.
    fn written<'x, 'a>(&self, expression: &'x Expression<'a>) -> Option<WrittenMarkup<'x, 'a>> {
        let reading = Reading {
            source: self.text,
            limits: self.limits,
            is_raw: &|tag| self.is_raw(tag),
        };
        WrittenMarkup::of(expression, &reading)
    }

    /// Whether `expression` is a call of an intrinsic.
    fn is_explicit(&self, expression: &Expression<'_>) -> bool {
        matches!(
            transparent(expression),
            Expression::CallExpression(call) if self.intrinsic(&call.callee).is_some()
        )
    }

    /// Ask about `template` and what is written in it. Its text is as it is
    /// spelled where `raw`.
    fn template(&mut self, template: &TemplateLiteral<'_>, raw: bool) {
        self.ask_of(template, raw);
        self.within(true, |asker| {
            for expression in &template.expressions {
                asker.visit_expression(expression);
            }
        });
    }

    /// Ask about `template` itself, whose text is as it is spelled where
    /// `raw`.
    fn ask_of(&mut self, template: &TemplateLiteral<'_>, raw: bool) {
        if template.quasis.iter().any(element_has_letter) {
            let whole = match template.quasis.as_slice() {
                [only] if raw => Some(only.value.raw.as_str()),
                [only] if !only.lone_surrogates => only.value.cooked.as_deref(),
                _ => None,
            };
            let parts = template.quasis.iter().map(|part| match &part.value.cooked {
                Some(cooked) if !raw => cooked.as_str(),
                _ => part.value.raw.as_str(),
            });
            self.ask(template.span, whole, reads_as_a_name(parts));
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
            || (self.is_silent(object) && !self.profile.names_intrinsic(name))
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
            "register" if is_named(object, &["serviceWorker"]) => ALL,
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

/// Whether the attribute `name` holds no text: one of the lists, or a `data-`
/// attribute.
pub(crate) fn quiet_attribute(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    QUIET_ATTRIBUTES.contains(&name.as_str())
        || QUIET_ARIA.contains(&name.as_str())
        || name.starts_with("data-")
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
        if let Some(written) = self.markup_of(expression) {
            self.markup(&written);
            // What its tag is made with is no part of the markup.
            if let Expression::TaggedTemplateExpression(tagged) = expression {
                self.visit_expression(&tagged.tag);
            }
        } else if is_sum(expression) {
            // What is joined is read here, so that a sum of many, each of which
            // is one of fewer, is read as markup, or not, once.
            self.within(true, |asker| {
                for joined in Self::joined(expression) {
                    asker.visit_expression(joined);
                }
            });
        } else if hands_on(expression) {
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
            // All its value holds is kept as written, for the reason beside
            // it.
            Some(Intrinsic::NoIntent) => {
                if let Some(value) = call.arguments.first() {
                    let around = (self.keeping, self.part);
                    (self.keeping, self.part) = (Some(call.span), false);
                    self.visit_argument(value);
                    (self.keeping, self.part) = around;
                }
                return;
            }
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
        // What `noIntent()` keeps is what a call gives, and not what the call
        // is given.
        self.within(made || self.keeping.is_some(), |asker| {
            asker.callee(&call.callee);
            asker.arguments(&call.arguments, quiet, asker.quiet && made);
        });
    }

    fn visit_new_expression(&mut self, new: &NewExpression<'a>) {
        if !self.live() {
            return;
        }
        let quiet = self.quiet_construction(&new.callee);
        self.within(self.keeping.is_some(), |asker| {
            asker.visit_expression(&new.callee);
            asker.arguments(&new.arguments, quiet, false);
        });
    }

    fn visit_tagged_template_expression(&mut self, tagged: &TaggedTemplateExpression<'a>) {
        let raw = self.is_raw(&tagged.tag);
        self.at(self.quiet && raw, |asker| {
            asker.within(asker.keeping.is_some() && !raw, |asker| {
                asker.visit_expression(&tagged.tag);
                asker.template(&tagged.quasi, raw);
            });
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
            let text = literal.value.as_str();
            let whole = (!literal.lone_surrogates).then_some(text);
            self.ask(literal.span, whole, reads_as_a_name(std::iter::once(text)));
        }
    }

    fn visit_template_literal(&mut self, template: &TemplateLiteral<'a>) {
        self.template(template, false);
    }
}

#[cfg(test)]
mod tests {
    use intlify_authoring::{AuthoringFailure, AuthoringLimitKind, Detail};
    use oxc_allocator::Allocator;

    use super::*;
    use crate::analysis::analyze_unit;
    use crate::grammar::Grammar;
    use crate::limits::tests::generous;
    use crate::test_support::{
        admit, context, nodes_profile, parse, reporter, snapshot, NODES_PRELUDE, UNIT,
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

    /// Where each string is warned of, and where all the others are at once,
    /// when a unit has `strings` of them, each of two bytes and right after
    /// the one before, `listed` at most are listed one by one, and `room`
    /// records are left.
    fn warned(
        strings: u32,
        listed: u64,
        room: u64,
    ) -> Result<[Vec<(u64, u64)>; 2], ProducerFailure> {
        let source = snapshot(UNIT, Grammar::JsModule, "''".repeat(8).as_bytes());
        let mut reporter = Reporter::new(source, room);
        let spans = (0..strings).map(|index| Span::new(index * 2, index * 2 + 2));
        let spans = spans.map(|span| (span, Asked::String));
        Undecided::new(spans.collect(), listed).warn(&mut reporter)?;
        let (mut each, mut others) = (Vec::new(), Vec::new());
        for diagnostic in reporter.into_diagnostics() {
            let range = diagnostic.location().range().expect("a place in the unit");
            let warned = match diagnostic.detail().map(Detail::as_str) {
                Some("text-undecided") => &mut each,
                Some("text-undecided-rest") => &mut others,
                other => panic!("{other:?}"),
            };
            warned.push((range.start(), range.end()));
        }
        Ok([each, others])
    }

    #[test]
    fn one_record_stands_for_the_strings_past_the_bound() {
        assert_eq!(warned(2, 3, 9), Ok([vec![(0, 2), (2, 4)], vec![]]));
        assert_eq!(warned(3, 3, 9), Ok([vec![(0, 2), (2, 4), (4, 6)], vec![]]));
        assert_eq!(
            warned(5, 3, 9),
            Ok([vec![(0, 2), (2, 4), (4, 6)], vec![(6, 10)]])
        );
    }

    #[test]
    fn strings_none_of_which_is_listed_are_strings_still() {
        assert_eq!(warned(2, 0, 9), Ok([vec![], vec![(0, 4)]]));
        assert!(!Undecided::new(vec![(Span::new(0, 2), Asked::String)], 0).is_empty());
    }

    #[test]
    fn one_record_stands_for_the_strings_that_lack_their_own() {
        assert_eq!(warned(3, 3, 3), Ok([vec![(0, 2), (2, 4), (4, 6)], vec![]]));
        assert_eq!(warned(3, 3, 2), Ok([vec![(0, 2)], vec![(2, 6)]]));
        // With those past the bound.
        assert_eq!(warned(5, 3, 3), Ok([vec![(0, 2), (2, 4)], vec![(4, 10)]]));
        assert_eq!(warned(5, 3, 1), Ok([vec![], vec![(0, 10)]]));
    }

    #[test]
    fn strings_with_no_record_left_fail_rather_than_go_unsaid() {
        assert_eq!(
            warned(1, 3, 0),
            Err(ProducerFailure::Authoring(AuthoringFailure::Limit(
                AuthoringLimitKind::Diagnostics
            )))
        );
        assert_eq!(warned(0, 3, 0), Ok([vec![], vec![]]));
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
            declared: Vec::new(),
            reported: Vec::new(),
            shown: &BTreeSet::new(),
            left: &BTreeSet::new(),
            plain: &BTreeSet::new(),
            text: &text,
            limits: &generous(),
            kept: BTreeMap::new(),
        };
        let stopped = ask(&parsed, known, 1, &reporter(&text), &|| true);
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
            "d",
            "points",
            "sandbox",
            "srcset",
            "transform",
            "data-label",
            "Data-X",
            "aria-hidden",
            "ARIA-LabelledBy",
            "aria-keyshortcuts",
        ] {
            assert!(quiet_attribute(name), "{name}");
        }
        for name in [
            "title",
            "aria-label",
            "ARIA-Description",
            "aria-valuetext",
            // One nothing here knows, and one that is misspelt.
            "aria-colindextext",
            "aria-labl",
            "aria-expand",
            "value",
            "x-label",
        ] {
            assert!(!quiet_attribute(name), "{name}");
        }
    }

    #[test]
    fn each_attribute_of_aria_holds_no_text_or_is_told() {
        // The states and properties of WAI-ARIA 1.2.
        let names = "activedescendant atomic autocomplete busy checked colcount colindex colspan \
                     controls current describedby details disabled dropeffect errormessage expanded \
                     flowto grabbed haspopup hidden invalid keyshortcuts label labelledby level live \
                     modal multiline multiselectable orientation owns placeholder posinset pressed \
                     readonly relevant required roledescription rowcount rowindex rowspan selected \
                     setsize sort valuemax valuemin valuenow valuetext";
        let told = names
            .split_whitespace()
            .filter(|name| !quiet_attribute(&format!("aria-{name}")));
        assert_eq!(
            told.collect::<Vec<_>>(),
            ["label", "placeholder", "roledescription", "valuetext"]
        );
    }
}
