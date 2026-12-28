// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! Which strings the code formats itself.
//!
//! A message formats a date or a number in the locale it is shown in, so it
//! takes the value itself. A string formatted before the message gets it
//! keeps the form it was given, whichever locale the message is shown in.
//! No type is known, so such a string is found by the name of the method
//! that gives it: the methods of numbers and dates have names of their own.
//! `format()` has not, so it counts only of what the code makes of `Intl`.
//!
//! What a name holds is decided by all that the code gives it, as far as that
//! is one of these: text the code writes; such a string, and text with one
//! in it; a function, by all that it returns; a list, by its elements; and an
//! object, by its members. That is decided once all that the name is made of
//! is known, wherever it is declared. Names that are made of each other, and
//! those that are made of such names, are read until nothing changes, up to a
//! limit. A name another unit exports holds what the build says.
//!
//! The warning stops a production build, so nothing is said of a value that
//! may be anything else, as one of a parameter, a class or a function of a
//! library. Text the code writes itself is no such thing: `return 'free'`
//! beside `return total.toFixed(2)` changes nothing. Only what the value
//! itself chooses is read apart, as in `label ?? total.toFixed(2)`: that
//! gives the message a formatted string whenever it chooses one.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use intlify_authoring::{Diagnostic, DiagnosticOrigin, ReasonFamily, Region, Severity, Stage};
use oxc_ast::ast::{
    Argument, ArrayExpression, ArrayExpressionElement, BinaryOperator, BindingPattern,
    CallExpression, ChainElement, ExportDefaultDeclaration, ExportDefaultDeclarationKind,
    Expression, Function, FunctionBody, IdentifierReference, MemberExpression, ObjectExpression,
    ObjectPropertyKind, PropertyKind, ReturnStatement, Statement, Super, ThisExpression,
};
use oxc_ast::AstKind;
use oxc_ast_visit::{walk, Visit};
use oxc_semantic::{AstNodes, NodeId, ScopeFlags, Scoping, SymbolId};
use oxc_span::{GetSpan, Span};

use crate::binding::{Intrinsic, IntrinsicSymbols};
use crate::detail;
use crate::parse::Parsed;
use crate::producer::failure::ProducerFailure;
use crate::producer::report::Reporter;
use crate::span::SpanReporter;
use crate::syntax::{sets_prototype, transparent};

mod uses;

pub(crate) use uses::{Use, Uses};

use uses::name_of;

/// The methods of a number and a date that give it as text in one form, and
/// how many arguments each takes. One called with more is taken for another:
/// a unit's own `toFixed(value, digits)` may well give a number.
const FORMATTERS: [(&str, usize); 10] = [
    ("toDateString", 0),
    ("toExponential", 1),
    ("toFixed", 1),
    ("toGMTString", 0),
    ("toLocaleDateString", 2),
    ("toLocaleString", 2),
    ("toLocaleTimeString", 2),
    ("toPrecision", 1),
    ("toTimeString", 0),
    ("toUTCString", 0),
];

/// What `Intl` has to format a value that a message formats itself, and the
/// methods that do.
const INTL_FORMATTERS: [&str; 2] = ["DateTimeFormat", "NumberFormat"];
const INTL_METHODS: [&str; 2] = ["format", "formatRange"];

/// The method that gives a list of what a function makes of each element,
/// unless it is known for one of an object the code writes.
const MAP: &str = "map";

/// The most times a name is read to find what it holds where names are made of
/// each other, taken over those names and the ones that are made of them, or
/// over this many when they are fewer: one object may need a reading for each
/// of its functions. Past it nothing is said of any value.
const MOST_READ: usize = 16;

/// The most functions that are followed inside one another: one that is made
/// by another, as `price` is by `const price = money('USD')`, is.
const MOST_FUNCTIONS: usize = 2;

/// The most members of which something is known that an object is followed
/// with. One with more is a table, and each name it is given may have a copy.
const MOST_MEMBERS: usize = 256;

/// The most expressions inside one another that are read of one value.
const MOST_NESTED: usize = 256;

/// The name of what a unit exports by default without one: no name of a unit
/// is this.
pub(crate) const UNNAMED: &str = "default";

/// How many arguments the one of the [`FORMATTERS`] that is `name` takes.
fn formatter_takes(name: &str) -> Option<usize> {
    let formatter = FORMATTERS.iter().find(|(formatter, _)| *formatter == name);
    formatter.map(|(_, most)| *most)
}

/// What a value is, as far as text is made of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Held {
    /// Something of which nothing is known.
    Other,
    /// No value.
    Nothing,
    /// Text the code writes itself, or a message.
    Written,
    /// A string the code formats.
    Formatted,
    /// Text that has one in it.
    Text,
    /// One of the two when the code chooses it, and something else when not.
    Chosen,
    /// What `Intl` has to format a value.
    Formatter,
    /// A function that does nothing with its `this`, by what it gives.
    Function(Arc<Held>),
    /// A list, by what each element is, and what the text of them all is.
    List(Arc<(Held, Held)>),
    /// An object, by its members, but those of which nothing is known.
    Object(Arc<BTreeMap<String, Held>>),
}

impl Held {
    fn function(gives: Self) -> Self {
        let is_known = gives != Self::Chosen;
        let gives = if is_known { gives } else { Self::Other };
        Self::Function(Arc::new(gives.within(MOST_FUNCTIONS - 1)))
    }

    /// This, but for the functions that are inside more than `most` others:
    /// two that give each other would have no end.
    fn within(self, most: usize) -> Self {
        match self {
            Self::Function(_) if most == 0 => Self::Other,
            Self::Function(gives) => Self::Function(Arc::new((*gives).clone().within(most - 1))),
            Self::Object(members) => {
                let members = members.iter();
                let members = members.map(|(name, held)| (name.clone(), held.clone().within(most)));
                Self::object(members.collect())
            }
            held => held,
        }
    }

    /// A list of `elements`, each by what it is and what it adds to the text
    /// of them all. Which one a place has is not known, so it is known only
    /// when they are all the same.
    fn list(elements: &[(Self, Self)]) -> Self {
        let first = elements
            .first()
            .map_or(Self::Nothing, |(first, _)| first.clone());
        let is_text = matches!(first, Self::Written | Self::Formatted | Self::Text);
        let is_known = is_text && elements.iter().all(|(element, _)| *element == first);
        let text = Self::text(elements.iter().map(|(_, text)| text.clone()));
        Self::List(Arc::new((if is_known { first } else { Self::Other }, text)))
    }

    /// An object with `members`. What is in an object or a list that is one of
    /// them is not followed.
    pub(crate) fn object(members: BTreeMap<String, Self>) -> Self {
        let is_known = |held: &Self| {
            !matches!(
                held,
                Self::Other | Self::Chosen | Self::List(_) | Self::Object(_)
            )
        };
        let members = members.into_iter().filter(|(_, held)| is_known(held));
        let mut members: BTreeMap<String, Self> = members.collect();
        if members.len() > MOST_MEMBERS {
            members.clear();
        }
        Self::Object(Arc::new(members))
    }

    /// What a text made of all of `parts` is.
    fn text(parts: impl IntoIterator<Item = Self>) -> Self {
        let mut text = Self::Written;
        for part in parts {
            match part {
                Self::Formatted | Self::Text => return Self::Text,
                Self::Chosen => text = Self::Chosen,
                Self::Nothing | Self::Written => {}
                _ if text == Self::Chosen => {}
                _ => text = Self::Other,
            }
        }
        text
    }

    /// Whether it is a string the code formats, or is one when it is chosen.
    fn is_formatted(&self) -> bool {
        matches!(self, Self::Formatted | Self::Text | Self::Chosen)
    }

    /// What it is when it is this or `other`, and the code does not say which
    /// where it is read.
    fn or(self, other: Self) -> Self {
        match (self, other) {
            (Self::Nothing, held) | (held, Self::Nothing) => held,
            (one, other) if one == other => one,
            (Self::Written, held @ (Self::Formatted | Self::Text))
            | (held @ (Self::Formatted | Self::Text), Self::Written) => held,
            (Self::Formatted, Self::Text) | (Self::Text, Self::Formatted) => Self::Text,
            (Self::Function(one), Self::Function(other)) => {
                Self::function((*one).clone().or((*other).clone()))
            }
            (Self::Object(one), Self::Object(other)) => {
                let both = one.iter().filter_map(|(name, held)| {
                    let other = other.get(name)?.clone();
                    Some((name.clone(), held.clone().or(other)))
                });
                Self::object(both.collect())
            }
            _ => Self::Other,
        }
    }

    /// What it is when the code chooses this or `other` where it is read.
    fn or_chosen(self, other: Self) -> Self {
        let is_formatted = self.is_formatted() || other.is_formatted();
        match self.or(other) {
            Self::Other if is_formatted => Self::Chosen,
            held => held,
        }
    }

    /// What its member `name` is.
    fn member(&self, name: &str) -> Self {
        match self {
            Self::Object(members) => members.get(name).cloned().unwrap_or(Self::Other),
            Self::Formatter if INTL_METHODS.contains(&name) => Self::function(Self::Formatted),
            _ => Self::Other,
        }
    }

    /// What one of its elements is. One of a text is not known: what is taken
    /// for a text may be a key and its value, as what a `Map` gives is.
    fn element(&self) -> Self {
        match self {
            Self::List(list) => list.0.clone(),
            _ => Self::Other,
        }
    }

    /// What a part of the text it is, is. That of a text with a formatted
    /// string in it may be what is around that.
    fn part(&self) -> Self {
        match self {
            Self::Written | Self::Formatted => self.clone(),
            _ => Self::Other,
        }
    }

    /// What it gives when it is called.
    fn called(&self) -> Self {
        match self {
            Self::Function(gives) => (**gives).clone(),
            _ => Self::Other,
        }
    }
}

/// What a unit has to know of the others it is read with, beside what the
/// names it imports hold.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Others {
    /// Whether all of them are read, and what their names hold is known:
    /// nothing is said of any value if not.
    pub(crate) is_whole: bool,
    /// What they do with the names it exports, by the names it declares.
    pub(crate) used: BTreeMap<String, Use>,
    /// The names of the methods that one of them has of its own.
    pub(crate) methods: BTreeSet<String>,
}

impl Default for Others {
    fn default() -> Self {
        Self {
            is_whole: true,
            used: BTreeMap::new(),
            methods: BTreeSet::new(),
        }
    }
}

/// What each name the top level of `parsed` declares holds, and what it
/// exports by default without one, given what the names it imports hold; or
/// nothing when that is not found out in time.
pub(crate) fn exported(
    parsed: &Parsed<'_>,
    intrinsics: &IntrinsicSymbols,
    imported: &BTreeMap<String, Held>,
    others: &Others,
) -> Option<BTreeMap<String, Held>> {
    let scoping = parsed.semantic.scoping();
    let mut reader = Names::read(parsed, intrinsics, imported, others)?;
    let default = parsed
        .program
        .body
        .iter()
        .find_map(|statement| match statement {
            Statement::ExportDefaultDeclaration(export) => reader.default(export),
            _ => None,
        });
    let default = default.map(|held| match others.used.get(UNNAMED) {
        Some(used) => used.keeps(&held),
        None => held,
    });
    let top = scoping.iter_bindings_in(scoping.root_scope_id());
    let named = top.filter_map(|symbol| {
        let name = scoping.symbol_name(symbol);
        let held = reader.names.get(&symbol)?.clone();
        (!imported.contains_key(name)).then(|| (name.to_owned(), held))
    });
    let named = named.chain(default.map(|held| (UNNAMED.to_owned(), held)));
    Some(named.collect())
}

/// Warn at each value a use of `parsed` gives a message that is a string the
/// code formats, given what the names it imports hold.
pub(crate) fn warn(
    parsed: &Parsed<'_>,
    intrinsics: &IntrinsicSymbols,
    imported: &BTreeMap<String, Held>,
    others: &Others,
    reporter: &mut Reporter,
) -> Result<(), ProducerFailure> {
    if !others.is_whole {
        return Ok(());
    }
    let Some(reader) = Names::read(parsed, intrinsics, imported, others) else {
        return Ok(());
    };
    let found = Vec::new();
    let mut values = Values { reader, found };
    values.visit_program(parsed.program);
    for (name, span) in values.found {
        let region = Region::new(reporter.source().clone(), reporter.range(span)?)
            .map_err(|_| reporter.invariant())?;
        reporter.push(
            Diagnostic::new(
                Stage::HostDiscovery,
                DiagnosticOrigin::Authoring(ReasonFamily::AuthoringFormUnsupported),
                Severity::Warning,
                region,
            )
            .with_detail(detail::value_preformatted())
            .with_parameter(&name),
        )?;
    }
    Ok(())
}

/// Finds the values the uses give a message that are strings the code
/// formats.
struct Values<'r> {
    reader: Reader<'r>,
    found: Vec<(String, Span)>,
}

impl<'a> Visit<'a> for Values<'_> {
    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        let message = match self.reader.intrinsic(&call.callee) {
            Some(Intrinsic::Intent) => call.arguments.get(1),
            Some(Intrinsic::IntentNodes) => call.arguments.get(2),
            _ => None,
        };
        let message = message.and_then(Argument::as_expression).map(transparent);
        if let Some(Expression::ObjectExpression(object)) = message {
            for property in &object.properties {
                let ObjectPropertyKind::ObjectProperty(property) = property else {
                    continue;
                };
                if let Some(name) = name_of(&property.key) {
                    if self.reader.value(&property.value).is_formatted() {
                        self.found.push((name, property.value.span()));
                    }
                }
            }
        }
        walk::walk_call_expression(self, call);
    }
}

/// Reads what expressions give against what the names hold.
struct Reader<'r> {
    scoping: &'r Scoping,
    intrinsics: &'r IntrinsicSymbols,
    /// The names of the methods that the units have of their own.
    methods: BTreeSet<String>,
    /// What each name holds that is not something else.
    names: BTreeMap<SymbolId, Held>,
    /// The names of which it is not known yet what they hold.
    unread: BTreeSet<SymbolId>,
    /// Those of them that were read since this was emptied: what was made of
    /// them may be something else once they are known.
    early: BTreeSet<SymbolId>,
    /// The name that is given what is read: what it holds adds nothing to it.
    given: Option<SymbolId>,
    nested: usize,
}

impl Reader<'_> {
    fn symbol(&self, name: &IdentifierReference<'_>) -> Option<SymbolId> {
        let reference = self.scoping.get_reference(name.reference_id.get()?);
        reference.symbol_id()
    }

    /// Whether `expression` is the name `name`, and no unit declares it.
    fn is_global(&self, expression: Option<&Expression<'_>>, name: &str) -> bool {
        match expression {
            Some(Expression::Identifier(is)) => is.name == name && self.symbol(is).is_none(),
            _ => false,
        }
    }

    /// The intrinsic that `callee` names, if it names one.
    fn intrinsic(&self, callee: &Expression<'_>) -> Option<Intrinsic> {
        match callee {
            Expression::Identifier(name) => self.intrinsics.get(self.symbol(name)?),
            _ => None,
        }
    }

    /// What `expression` gives.
    fn value(&mut self, expression: &Expression<'_>) -> Held {
        if self.nested == MOST_NESTED {
            return Held::Other;
        }
        self.nested += 1;
        let held = self.composed(transparent(expression));
        self.nested -= 1;
        held
    }

    fn composed(&mut self, expression: &Expression<'_>) -> Held {
        match expression {
            Expression::StringLiteral(_) => Held::Written,
            Expression::NullLiteral(_) => Held::Nothing,
            Expression::Identifier(name) => self.name(name),
            Expression::TemplateLiteral(template) => {
                Held::text(template.expressions.iter().map(|part| self.value(part)))
            }
            Expression::BinaryExpression(binary) if binary.operator == BinaryOperator::Addition => {
                // A long concatenation nests on its left.
                let mut parts = vec![self.value(&binary.right)];
                let mut left = &binary.left;
                while let Expression::BinaryExpression(binary) = left {
                    if binary.operator != BinaryOperator::Addition {
                        break;
                    }
                    parts.push(self.value(&binary.right));
                    left = &binary.left;
                }
                parts.push(self.value(left));
                Held::text(parts)
            }
            // What is before `&&` is given only when it is empty.
            Expression::LogicalExpression(logical) if logical.operator.is_and() => {
                self.value(&logical.right)
            }
            Expression::LogicalExpression(logical) => {
                let left = self.value(&logical.left);
                left.or_chosen(self.value(&logical.right))
            }
            Expression::ConditionalExpression(conditional) => {
                let consequent = self.value(&conditional.consequent);
                consequent.or_chosen(self.value(&conditional.alternate))
            }
            Expression::SequenceExpression(sequence) => {
                let last = sequence.expressions.last();
                last.map_or(Held::Other, |last| self.value(last))
            }
            Expression::AwaitExpression(awaited) => self.value(&awaited.argument),
            Expression::ArrayExpression(array) => self.list(array),
            Expression::ObjectExpression(object) => self.object(object),
            Expression::FunctionExpression(function) => self.function(function),
            Expression::ArrowFunctionExpression(arrow) => {
                let gives = match arrow.get_expression() {
                    Some(expression) => self.value(expression),
                    None => self.returned(&arrow.body),
                };
                Held::function(gives)
            }
            Expression::NewExpression(made) => match self.value(&made.callee).called() {
                Held::Formatter => Held::Formatter,
                _ => Held::Other,
            },
            Expression::CallExpression(call) => self.call(call),
            Expression::ChainExpression(chain) => match &chain.expression {
                ChainElement::CallExpression(call) => self.call(call),
                ChainElement::TSNonNullExpression(inner) => self.value(&inner.expression),
                other => self.member(other.as_member_expression()),
            },
            other => self.member(other.as_member_expression()),
        }
    }

    /// What the name `name` holds.
    fn name(&mut self, name: &IdentifierReference<'_>) -> Held {
        let Some(symbol) = self.symbol(name) else {
            return match name.name.as_str() {
                "undefined" => Held::Nothing,
                "Intl" => {
                    let formatter = |name: &str| (name.to_owned(), Held::function(Held::Formatter));
                    Held::object(INTL_FORMATTERS.map(formatter).into())
                }
                _ => Held::Other,
            };
        };
        if self.given == Some(symbol) {
            return Held::Nothing;
        }
        if self.unread.contains(&symbol) {
            self.early.insert(symbol);
        }
        self.names.get(&symbol).cloned().unwrap_or(Held::Other)
    }

    /// What `export` gives the units that import it, unless that is a class.
    fn default(&mut self, export: &ExportDefaultDeclaration<'_>) -> Option<Held> {
        match &export.declaration {
            ExportDefaultDeclarationKind::FunctionDeclaration(function) => {
                Some(self.function(function))
            }
            other => Some(self.value(other.as_expression()?)),
        }
    }

    /// What reading `member` gives.
    fn member(&mut self, member: Option<&MemberExpression<'_>>) -> Held {
        let Some(member) = member else {
            return Held::Other;
        };
        let object = self.value(member.object());
        match (member.static_property_name(), member) {
            (Some(name), _) => object.member(name),
            (None, MemberExpression::ComputedMemberExpression(_)) => object.element(),
            _ => Held::Other,
        }
    }

    fn list(&mut self, array: &ArrayExpression<'_>) -> Held {
        let elements = array.elements.iter().map(|element| match element {
            ArrayExpressionElement::SpreadElement(spread) => match self.value(&spread.argument) {
                Held::List(list) => (*list).clone(),
                _ => (Held::Other, Held::Other),
            },
            element => {
                let element = element.as_expression();
                let element = element.map_or(Held::Other, |element| self.value(element));
                (element.clone(), element)
            }
        });
        Held::list(&elements.collect::<Vec<_>>())
    }

    /// What `object` is: one with a function that runs when a member is read,
    /// or with a prototype of its own, is something else.
    fn object(&mut self, object: &ObjectExpression<'_>) -> Held {
        let mut members = BTreeMap::new();
        for property in &object.properties {
            let ObjectPropertyKind::ObjectProperty(property) = property else {
                // It may have any member in place of those before it.
                members.clear();
                continue;
            };
            let name = name_of(&property.key).filter(|_| property.kind == PropertyKind::Init);
            let Some(name) = name.filter(|_| !sets_prototype(property)) else {
                return Held::Other;
            };
            members.insert(name, self.value(&property.value));
        }
        Held::object(members)
    }

    /// What `function` is, unless it does something with its `this`, gives
    /// its values one by one, or has no body.
    fn function(&mut self, function: &Function<'_>) -> Held {
        let mut uses_this = UsesThis(false);
        walk::walk_function(&mut uses_this, function, ScopeFlags::empty());
        match &function.body {
            Some(body) if !function.generator && !uses_this.0 => {
                Held::function(self.returned(body))
            }
            _ => Held::Other,
        }
    }

    /// What `body`, a function's, returns.
    fn returned(&mut self, body: &FunctionBody<'_>) -> Held {
        let mut returned = Returned {
            reader: self,
            held: Held::Nothing,
        };
        returned.visit_function_body(body);
        returned.held
    }

    /// What `call` gives.
    fn call(&mut self, call: &CallExpression<'_>) -> Held {
        let callee = transparent(&call.callee);
        match self.intrinsic(callee) {
            // The code need not write what it says is kept.
            Some(Intrinsic::NoIntent) if self.argument(call, 0) != Held::Written => {
                return Held::Other;
            }
            Some(Intrinsic::Intent | Intrinsic::NoIntent) => return Held::Written,
            Some(Intrinsic::IntentNodes | Intrinsic::Mf2) => return Held::Other,
            None => {}
        }
        if self.is_global(Some(callee), "String") {
            return self.argument(call, 0);
        }
        let member = callee.as_member_expression();
        let method = member.and_then(|member| Some((member, member.static_property_name()?)));
        let Some((member, name)) = method else {
            return self.value(callee).called();
        };
        let of = self.value(member.object());
        match &of {
            Held::Function(_) | Held::Object(_) | Held::Formatter => of.member(name).called(),
            _ => self.method(of, name, call),
        }
    }

    /// What the method `name` of `of`, a text, a list, or something else,
    /// gives when `call` calls it.
    fn method(&mut self, of: Held, name: &str, call: &CallExpression<'_>) -> Held {
        if self.methods.contains(name) {
            return Held::Other;
        }
        if let Some(most) = formatter_takes(name) {
            let is_that = call.arguments.len() <= most;
            return if is_that {
                Held::Formatted
            } else {
                Held::Other
            };
        }
        if name == MAP {
            let made = self.argument(call, 0).called();
            return Held::list(&[(made.clone(), made)]);
        }
        match of {
            Held::List(list) => self.of_list(&list, name, call),
            Held::Nothing | Held::Written | Held::Formatted | Held::Text | Held::Chosen => {
                self.of_text(of, name, call)
            }
            _ => Held::Other,
        }
    }

    /// What the method `name` of the text `of` gives when `call` calls it.
    fn of_text(&mut self, of: Held, name: &str, call: &CallExpression<'_>) -> Held {
        match name {
            "charAt" | "slice" | "substr" | "substring" => of.part(),
            "split" => Held::list(&[(of.part(), of.part())]),
            "normalize" | "repeat" | "toLocaleLowerCase" | "toLocaleUpperCase" | "toLowerCase"
            | "toString" | "toUpperCase" | "trim" | "trimEnd" | "trimStart" => of,
            // It has what these put in it, too.
            "padEnd" | "padStart" | "replace" | "replaceAll" => {
                Held::text([of, self.argument(call, 1)])
            }
            _ => Held::Other,
        }
    }

    /// What the method `name` of `list` gives when `call` calls it.
    fn of_list(&mut self, list: &Arc<(Held, Held)>, name: &str, call: &CallExpression<'_>) -> Held {
        let (element, text) = &**list;
        let function = call.arguments.first().and_then(Argument::as_expression);
        match name {
            "join" => Held::text([text.clone(), self.argument(call, 0)]),
            "at" | "find" | "findLast" | "pop" | "shift" => element.clone(),
            "reverse" | "sort" | "toReversed" | "toSorted" => Held::List(list.clone()),
            // What it leaves out has nothing in it.
            "filter" if self.is_global(function, "Boolean") => Held::List(list.clone()),
            "filter" | "slice" => Held::list(&[(element.clone(), element.clone())]),
            _ => Held::Other,
        }
    }

    /// What `call` is given at `place`, or no value when it is given less.
    fn argument(&mut self, call: &CallExpression<'_>, place: usize) -> Held {
        for (at, argument) in call.arguments.iter().enumerate() {
            match argument.as_expression() {
                Some(argument) if at == place => return self.value(argument),
                Some(_) => {}
                // It puts as many as it has.
                None => return Held::Other,
            }
        }
        Held::Nothing
    }
}

/// Reads the `return` statements of one function, not those of the functions
/// inside it.
struct Returned<'x, 'r> {
    reader: &'x mut Reader<'r>,
    held: Held,
}

impl<'a> Visit<'a> for Returned<'_, '_> {
    fn visit_return_statement(&mut self, statement: &ReturnStatement<'a>) {
        let value = statement.argument.as_ref();
        let value = value.map_or(Held::Nothing, |value| self.reader.value(value));
        self.held = std::mem::replace(&mut self.held, Held::Nothing).or(value);
    }

    fn visit_expression(&mut self, _expression: &Expression<'a>) {}

    fn visit_function(&mut self, _function: &Function<'a>, _flags: ScopeFlags) {}
}

/// Whether a function uses its `this`, beside the functions inside it that
/// have one of their own.
struct UsesThis(bool);

impl<'a> Visit<'a> for UsesThis {
    fn visit_this_expression(&mut self, _this: &ThisExpression) {
        self.0 = true;
    }

    fn visit_super(&mut self, _super: &Super) {
        self.0 = true;
    }

    fn visit_function(&mut self, _function: &Function<'a>, _flags: ScopeFlags) {}
}

/// Finds out what the names of a unit hold.
struct Names<'r, 'a> {
    reader: Reader<'r>,
    nodes: &'r AstNodes<'a>,
    uses: BTreeMap<SymbolId, Use>,
}

impl<'r, 'a> Names<'r, 'a> {
    /// A reader that knows what the names of `parsed` hold, given what those
    /// it imports do, or none when that is not found out in time.
    fn read(
        parsed: &'r Parsed<'a>,
        intrinsics: &'r IntrinsicSymbols,
        imported: &BTreeMap<String, Held>,
        others: &Others,
    ) -> Option<Reader<'r>> {
        let scoping = parsed.semantic.scoping();
        let mut uses = Uses::of(parsed.program, scoping);
        let root = scoping.root_scope_id();
        let named = |name: &String| scoping.get_binding(root, name.as_str().into());
        for (name, used) in &others.used {
            if let Some(symbol) = named(name) {
                uses.names.entry(symbol).or_default().join(used);
            }
        }
        uses.methods.extend(others.methods.iter().cloned());
        let imported = imported.iter();
        let imported = imported.filter_map(|(name, held)| Some((named(name)?, held.clone())));
        let names: BTreeMap<SymbolId, Held> = imported.collect();
        let unread = scoping.symbol_ids();
        let unread = unread.filter(|symbol| !names.contains_key(symbol));
        let mut read = Self {
            reader: Reader {
                scoping,
                intrinsics,
                methods: uses.methods,
                unread: unread.collect(),
                names,
                early: BTreeSet::new(),
                given: None,
                nested: 0,
            },
            nodes: parsed.semantic.nodes(),
            uses: uses.names,
        };
        read.settle();
        read.settle_circles().then_some(read.reader)
    }

    /// Find out what each name holds, once all that it is made of is known.
    /// What is left is made of itself, or of one that is.
    fn settle(&mut self) {
        let mut next: Vec<SymbolId> = self.reader.unread.iter().rev().copied().collect();
        // How many names each one waits for, and those that wait for each.
        let mut missing: BTreeMap<SymbolId, usize> = BTreeMap::new();
        let mut waiting: BTreeMap<SymbolId, Vec<SymbolId>> = BTreeMap::new();
        while let Some(symbol) = next.pop() {
            let held = self.held(symbol);
            let early = std::mem::take(&mut self.reader.early);
            if !early.is_empty() {
                missing.insert(symbol, early.len());
                for other in early {
                    waiting.entry(other).or_default().push(symbol);
                }
                continue;
            }
            self.hold(symbol, held);
            self.reader.unread.remove(&symbol);
            for other in waiting.remove(&symbol).into_iter().flatten() {
                if let Some(left) = missing.get_mut(&other) {
                    *left -= 1;
                    if *left == 0 {
                        next.push(other);
                    }
                }
            }
        }
    }

    /// Find out what the names that are left hold: each is taken for something
    /// unknown until it is read, and is read again when one it is made of
    /// changes. Give whether that ends in time.
    fn settle_circles(&mut self) -> bool {
        let mut next = self.reader.unread.clone();
        let mut left = MOST_READ * next.len().max(MOST_READ);
        let mut readers: BTreeMap<SymbolId, BTreeSet<SymbolId>> = BTreeMap::new();
        while !next.is_empty() {
            for symbol in std::mem::take(&mut next) {
                if left == 0 {
                    return false;
                }
                left -= 1;
                let held = self.held(symbol);
                for other in std::mem::take(&mut self.reader.early) {
                    readers.entry(other).or_default().insert(symbol);
                }
                if self.hold(symbol, held) {
                    next.extend(readers.get(&symbol).into_iter().flatten());
                }
            }
        }
        true
    }

    /// Note that the name `symbol` holds `held`, and say whether that is
    /// something new.
    fn hold(&mut self, symbol: SymbolId, held: Held) -> bool {
        let names = &mut self.reader.names;
        if held == Held::Other {
            return names.remove(&symbol).is_some();
        }
        names.insert(symbol, held.clone()) != Some(held)
    }

    /// What the name `symbol` holds, of all that the unit gives it.
    fn held(&mut self, symbol: SymbolId) -> Held {
        let scoping = self.reader.scoping;
        let declared = scoping.symbol_redeclarations(symbol).iter();
        let mut declared: Vec<_> = declared.map(|one| (one.declaration, one.span)).collect();
        if declared.is_empty() {
            // Only a name that is declared more than once has a list of them.
            let node = scoping.symbol_declaration(symbol);
            declared.push((node, scoping.symbol_span(symbol)));
        }
        let declared = declared.into_iter();
        let given = declared.filter_map(|(node, name)| self.declared(node, name));
        // An import, a class or an enum is something else.
        let Some(mut held) = given.reduce(Held::or) else {
            return Held::Other;
        };
        let mut is_written = false;
        for reference in scoping.get_resolved_references(symbol) {
            if reference.is_write() {
                is_written = true;
                held = held.or(self.written(symbol, reference.node_id()));
            }
        }
        let held = match self.uses.get(&symbol) {
            Some(used) => used.keeps(&held),
            None => held,
        };
        match held {
            // What it is given later may have what it held, and more.
            Held::Formatted if is_written => Held::Text,
            held => held,
        }
    }

    /// What the declaration `node` gives the name that it has at `name`. One
    /// of a type, which may have the same name, gives it nothing, as one of a
    /// class does.
    fn declared(&mut self, node: NodeId, name: Span) -> Option<Held> {
        let mut inside = self.nodes.ancestor_kinds(node);
        let held = match self.nodes.kind(node) {
            // What a namespace exports may be given a value by its name.
            _ if inside.any(|kind| matches!(kind, AstKind::TSModuleBlock(_))) => Held::Other,
            AstKind::VariableDeclarator(declarator) => {
                let held = match &declarator.init {
                    _ if self.is_given_elsewhere(node) => Held::Other,
                    Some(value) => self.reader.value(value),
                    // It holds nothing until it is given something.
                    None => Held::Nothing,
                };
                self.bound(&declarator.id, held, name)
            }
            // One without a body says nothing of what it gives.
            AstKind::Function(function) if function.body.is_none() => return None,
            AstKind::Function(function) => self.reader.function(function),
            AstKind::FormalParameter(parameter) => {
                let default = parameter.initializer.as_ref();
                let default = default.map_or(Held::Other, |default| self.reader.value(default));
                self.bound(&parameter.pattern, Held::Other.or_chosen(default), name)
            }
            AstKind::FormalParameterRest(_) | AstKind::CatchParameter(_) => Held::Other,
            _ => return None,
        };
        Some(held)
    }

    /// What the write at `node` gives the name `symbol`.
    fn written(&mut self, symbol: SymbolId, node: NodeId) -> Held {
        match self.nodes.parent_kind(node) {
            AstKind::AssignmentExpression(assignment) => match assignment.operator.as_str() {
                // What it held has been given to it before.
                "=" | "+=" | "&&=" | "||=" | "??=" => {
                    self.reader.given = Some(symbol);
                    let value = self.reader.value(&assignment.right);
                    self.reader.given = None;
                    value
                }
                _ => Held::Other,
            },
            _ => Held::Other,
        }
    }

    /// Whether the names that the declarator `node` declares are given their
    /// values by a loop that it is in the head of, or by another file.
    fn is_given_elsewhere(&self, node: NodeId) -> bool {
        let declaration = self.nodes.parent_id(node);
        let left = match self.nodes.parent_kind(declaration) {
            AstKind::ForInStatement(of) => Some(&of.left),
            AstKind::ForOfStatement(of) => Some(&of.left),
            _ => None,
        };
        match self.nodes.kind(declaration) {
            AstKind::VariableDeclaration(declaration) => {
                declaration.declare || left.is_some_and(|left| left.span() == declaration.span)
            }
            _ => false,
        }
    }

    /// What of `held` the pattern `pattern` gives the name that it has at
    /// `name`.
    fn bound(&mut self, pattern: &BindingPattern<'_>, held: Held, name: Span) -> Held {
        let has = |pattern: &BindingPattern<'_>| pattern.span().contains_inclusive(name);
        match pattern {
            BindingPattern::BindingIdentifier(_) => held,
            BindingPattern::ObjectPattern(object) => {
                let mut properties = object.properties.iter();
                match properties.find(|property| has(&property.value)) {
                    Some(property) => {
                        let member = name_of(&property.key).map(|key| held.member(&key));
                        self.bound(&property.value, member.unwrap_or(Held::Other), name)
                    }
                    // It is given the rest.
                    None => Held::Other,
                }
            }
            BindingPattern::ArrayPattern(array) => {
                let mut elements = array.elements.iter().flatten();
                match elements.find(|element| has(element)) {
                    Some(element) => self.bound(element, held.element(), name),
                    None => Held::Other,
                }
            }
            BindingPattern::AssignmentPattern(default) => {
                let default_held = self.reader.value(&default.right);
                self.bound(&default.left, held.or_chosen(default_held), name)
            }
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use intlify_authoring::Location;
    use oxc_allocator::Allocator;

    use super::*;
    use crate::binding;
    use crate::grammar::Grammar;
    use crate::test_support::{nodes_profile, parse, reporter, NODES_PRELUDE};

    /// Each value the unit `text` gives a message and the check warns at, when
    /// the names it imports hold `imported`: the parameter and the value's
    /// text.
    pub(crate) fn warned_with(
        grammar: Grammar,
        text: &str,
        imported: &BTreeMap<String, Held>,
        others: &Others,
    ) -> Vec<(String, String)> {
        let arena = Allocator::default();
        let parsed = parse(&arena, text, grammar);
        let mut reporter = reporter(text);
        let intrinsics =
            binding::scan(parsed.program, nodes_profile().binding_set(), &mut reporter).unwrap();
        warn(&parsed, &intrinsics, imported, others, &mut reporter).unwrap();
        let records = reporter.into_diagnostics();
        let found = records.iter().map(|record| {
            assert_eq!(record.detail(), Some(detail::value_preformatted()));
            assert_eq!(record.severity(), Severity::Warning);
            let Location::Region(region) = record.location() else {
                panic!("the warning points into the unit");
            };
            let range = region.range().start() as usize..region.range().end() as usize;
            let name = record.parameter().expect("a parameter").to_owned();
            (name, text[range].to_owned())
        });
        found.collect()
    }

    /// [`warned_with`], of `body` after the intrinsics' import, read alone.
    fn warned(body: &str) -> Vec<(String, String)> {
        let text = format!("{NODES_PRELUDE}{body}");
        let others = Others::default();
        warned_with(Grammar::TsModule, &text, &BTreeMap::new(), &others)
    }

    /// Whether giving `value` to a message as `$v`, after `before`, is warned
    /// about, at the value.
    pub(super) fn gives(before: &str, value: &str) -> bool {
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

    /// Check that each of `followed` is warned about, a value after what is
    /// before it, and that none of `left` is.
    fn check(followed: &[(&str, &str)], left: &[(&str, &str)]) {
        for (before, value) in followed {
            assert!(gives(before, value), "followed: {before} | {value}");
        }
        for (before, value) in left {
            assert!(!gives(before, value), "left: {before} | {value}");
        }
    }

    #[test]
    fn what_is_one_thing_or_another_is_what_both_are() {
        let list = || Held::list(&[(Held::Formatted, Held::Formatted)]);
        let object = |held: Held| Held::object(BTreeMap::from([("shown".to_owned(), held)]));
        let mut cases = vec![
            (Held::Nothing, Held::Nothing, Held::Nothing),
            (Held::Written, Held::Formatted, Held::Formatted),
            (Held::Written, Held::Text, Held::Text),
            (Held::Written, Held::Other, Held::Other),
            (Held::Formatted, Held::Text, Held::Text),
            (Held::Formatted, Held::Other, Held::Other),
            (Held::Formatted, Held::Chosen, Held::Other),
            (Held::Formatted, list(), Held::Other),
            (
                Held::function(Held::Written),
                Held::function(Held::Formatted),
                Held::function(Held::Formatted),
            ),
            (
                Held::function(Held::Other),
                Held::function(Held::Formatted),
                Held::function(Held::Other),
            ),
            (
                object(Held::Written),
                object(Held::Formatted),
                object(Held::Formatted),
            ),
            (
                object(Held::Other),
                object(Held::Formatted),
                object(Held::Other),
            ),
        ];
        for held in [
            Held::Other,
            Held::Written,
            Held::Formatted,
            Held::Text,
            Held::Chosen,
            Held::Formatter,
            Held::function(Held::Formatted),
            list(),
            object(Held::Formatted),
        ] {
            cases.push((held.clone(), held.clone(), held.clone()));
            cases.push((held.clone(), Held::Nothing, held));
        }
        for (one, other, both) in cases {
            assert_eq!(one.clone().or(other.clone()), both, "{one:?}, {other:?}");
            assert_eq!(other.clone().or(one.clone()), both, "{other:?}, {one:?}");
        }
    }

    #[test]
    fn a_text_is_what_its_parts_make_it() {
        for (parts, text) in [
            (vec![], Held::Written),
            (vec![Held::Written, Held::Nothing], Held::Written),
            (vec![Held::Written, Held::Other], Held::Other),
            (vec![Held::Other, Held::Formatted, Held::Other], Held::Text),
            (vec![Held::Other, Held::Text, Held::Other], Held::Text),
            (vec![Held::Other, Held::Chosen, Held::Other], Held::Chosen),
            (vec![Held::Chosen, Held::Formatted], Held::Text),
            (vec![Held::function(Held::Formatted)], Held::Other),
        ] {
            assert_eq!(Held::text(parts.clone()), text, "{parts:?}");
        }
    }

    #[test]
    fn a_function_is_known_inside_one_other() {
        let inside = |gives: Held| Held::function(Held::function(gives));
        let shown = Held::function(Held::Formatted);
        assert_eq!(inside(Held::Formatted).called(), shown);
        assert_eq!(inside(shown).called(), Held::function(Held::Other));
    }

    #[test]
    fn what_a_method_that_formats_gives_is_warned_about() {
        for (method, most) in [
            ("toDateString", ""),
            ("toExponential", "2"),
            ("toFixed", "2"),
            ("toGMTString", ""),
            ("toLocaleDateString", "'en', options"),
            ("toLocaleString", "'en', options"),
            ("toLocaleTimeString", "'en', options"),
            ("toPrecision", "2"),
            ("toTimeString", ""),
            ("toUTCString", ""),
        ] {
            assert!(gives("", &format!("given.{method}()")), "{method}");
            assert!(gives("", &format!("given.{method}({most})")), "{method}");
            // One that takes more is not the platform's.
            let more = if most.is_empty() { "date" } else { ", 2" };
            assert!(
                !gives("", &format!("given.{method}({most}{more})")),
                "{method}"
            );
        }
        check(
            &[
                ("", "total['toFixed'](2)"),
                ("", "total?.toFixed(2)"),
                ("", "total?.toFixed(2)!"),
                ("", "total.toFixed?.(2)"),
                ("", "cart.total().toFixed(2)"),
            ],
            &[
                ("", "total"),
                ("", "'Pro'"),
                ("", "total.toFixed"),
                ("", "toFixed(2)"),
                ("", "total[format](2)"),
                ("", "date.toISOString()"),
                ("", "names.join(', ')"),
            ],
        );
    }

    #[test]
    fn what_a_formatter_of_intl_gives_is_warned_about() {
        let usd = "const usd = new Intl.NumberFormat('en-US')";
        let money = "const money = (code) => new Intl.NumberFormat('en-US', { currency: code })";
        check(
            &[
                ("", "new Intl.NumberFormat('en-US').format(total)"),
                ("", "Intl.DateTimeFormat('en-US').format(date)"),
                (usd, "usd.format(total)"),
                (usd, "usd.formatRange(low, high)"),
                (usd, "totals.map(usd.format).join()"),
                (money, "money('USD').format(total)"),
                (
                    "const { NumberFormat } = Intl",
                    "new NumberFormat().format(total)",
                ),
                (
                    "const { format } = new Intl.NumberFormat()",
                    "format(total)",
                ),
                (
                    "const format = new Intl.NumberFormat().format",
                    "format(total)",
                ),
            ],
            &[
                // Nothing says what they are.
                ("", "usd.format(total)"),
                ("const usd = new Money('en-US')", "usd.format(total)"),
                ("const Intl = shop", "new Intl.NumberFormat().format(total)"),
                // No message formats a list itself.
                ("", "new Intl.ListFormat('en-US').format(names)"),
                (usd, "usd"),
                (usd, "usd.format"),
                (usd, "usd.formatToParts(total)"),
                (usd, "usd.resolvedOptions().locale"),
            ],
        );
    }

    #[test]
    fn text_with_a_formatted_string_in_it_is_warned_about() {
        let long = format!("total.toFixed(2){}", " + ''".repeat(400));
        check(
            &[
                ("", "(total.toFixed(2) as string)!"),
                ("", "'$' + total.toFixed(2)"),
                ("", "total.toFixed(2) + ' ' + unit"),
                ("", "unit + total.toFixed(2) + '.'"),
                ("", "(unit + total.toFixed(2)) + '.'"),
                ("", "`${total.toFixed(2)} ${unit}`"),
                ("", "`${unit} ${total.toFixed(2)}`"),
                ("", "`${label ?? total.toFixed(2)} of ${unit}`"),
                ("", "String(total.toFixed(2))"),
                ("", "(count(), total.toFixed(2))"),
                ("", "await total.toFixed(2)"),
                // It is there whenever there is a value.
                ("", "count && total.toFixed(2)"),
                ("", &long),
            ],
            &[
                ("", "Number(total.toFixed(2))"),
                ("const String = Number", "String(total.toFixed(2))"),
                ("", "+total.toFixed(2)"),
                ("", "total.toFixed(2) - 1"),
                ("", "total.toFixed(2) - 1 + ' left'"),
                ("", "total.toFixed(2) === '0.00'"),
                ("", "total.toFixed(2) ? 'paid' : 'free'"),
                ("", "total.toFixed(2) && count"),
                ("", "(total.toFixed(2), total)"),
                ("", "total.toFixed(2).length"),
                ("", "total.toFixed(2).includes('.')"),
                ("", "round(total.toFixed(2))"),
                ("", "new Total(total.toFixed(2))"),
                ("", "() => total.toFixed(2)"),
                ("", "visits[date.toLocaleDateString()]"),
            ],
        );
    }

    #[test]
    fn a_method_that_changes_a_text_gives_what_it_is_called_of() {
        for method in [
            "normalize()",
            "padEnd(8)",
            "padStart(8)",
            "repeat(2)",
            "replace('.', ',')",
            "replaceAll('.', ',')",
            "toLocaleLowerCase()",
            "toLocaleUpperCase()",
            "toLowerCase()",
            "toString()",
            "toUpperCase()",
            "trim()",
            "trimEnd()",
            "trimStart()",
        ] {
            for text in [
                "total.toFixed(2)",
                "`$${total.toFixed(2)}`",
                "(label ?? total.toFixed(2))",
            ] {
                let value = format!("{text}.{method}");
                assert!(gives("", &value), "{value}");
            }
            assert!(!gives("", &format!("name.{method}")), "{method}");
        }
    }

    #[test]
    fn a_text_has_what_a_method_puts_in_it() {
        // What the code writes itself changes nothing beside a formatted
        // string, and what is not known does.
        let beside = |value: &str| {
            let before =
                format!("function price(n) {{ if (!n) return {value}\nreturn n.toFixed(2) }}");
            gives(&before, "price(total)")
        };
        for value in [
            "'{n} kg'.replace('{n}', 'no')",
            "'{n} kg'.replaceAll('{n}', '')",
            "'free'.padEnd(8)",
            "'free'.padStart(8, '.')",
            "['for', 'free'].join(' ')",
            "['for', 'free'].join()",
        ] {
            assert!(beside(value), "{value}");
        }
        for value in [
            "'{n} kg'.replace('{n}', name)",
            "'{n} kg'.replace('{n}', () => name)",
            "'{n} kg'.replaceAll('{n}', name)",
            "'{n} kg'.replace(...names)",
            "'{n} kg'.replace('{n}', ...names)",
            "'free'.padEnd(8, name)",
            "'free'.padStart(8, name)",
            "['for', 'free'].join(name)",
            "['for', 'free'].join(...names)",
        ] {
            assert!(!beside(value), "{value}");
        }
        check(
            &[
                ("", "'{n} kg'.replace('{n}', total.toFixed(2))"),
                ("", "[name, total.toFixed(2)].join(unit)"),
            ],
            // This part may be what is put in it.
            &[
                ("", "total.toFixed(2).padStart(8)[0]"),
                ("", "total.toFixed(2).padEnd(8, name).slice(-1)"),
                ("", "total.toFixed(2).replace('.', name).split(' ')[0]"),
                ("", "total.toFixed(2).replaceAll('.', name).at(0)"),
            ],
        );
    }

    #[test]
    fn a_part_of_a_formatted_string_is_one() {
        for part in [
            ".charAt(0)",
            ".slice(0, 5)",
            ".substr(1)",
            ".substring(1)",
            ".split('.')[0]",
        ] {
            assert!(gives("", &format!("total.toFixed(2){part}")), "{part}");
            // This one may be what the code writes around it.
            let around = format!("`Total: ${{total.toFixed(2)}}`{part}");
            assert!(!gives("", &around), "{part}");
        }
        check(
            &[
                (
                    "const [day, time] = date.toLocaleString().split(', ')",
                    "time",
                ),
                ("const shown = total.toFixed(2)", "shown.split('.')[0]"),
            ],
            &[
                ("", "total.toFixed(2).split('.')"),
                // What a `Map` of the project gives has a key beside each.
                (
                    "const [[label, price]] = prices.map((n) => n.toFixed(2))",
                    "label",
                ),
                ("", "[...prices.map((n) => n.toFixed(2))][0][0]"),
                ("", "[...prices.map((n) => n.toFixed(2))][0].at(0)"),
            ],
        );
    }

    #[test]
    fn what_a_name_is_given_is_followed() {
        check(
            &[
                ("const shown = total.toFixed(2)", "shown"),
                (
                    "const text = total.toFixed(2)\nconst shown = `$${text}`",
                    "shown",
                ),
                ("let shown\nif (total) shown = total.toFixed(2)", "shown"),
                (
                    "let shown = 'free'\nif (total) shown = total.toFixed(2)",
                    "shown",
                ),
                (
                    "let shown = total.toFixed(2)\nif (low) shown = low.toFixed(1)",
                    "shown",
                ),
                (
                    "let shown = total.toFixed(2)\nif (low) shown = `$${low.toFixed(2)}`",
                    "shown",
                ),
                (
                    "let shown = total.toFixed(2)\nif (!total) shown = intent('Free')",
                    "shown",
                ),
                (
                    "let shown = total.toFixed(2)\nif (!total) shown = noIntent('N/A', 'A mark')",
                    "shown",
                ),
                (
                    "let shown = total.toFixed(2)\nif (!total) shown = 'free'.toUpperCase()",
                    "shown",
                ),
                (
                    "let shown = total.toFixed(2)\nif (!total) shown = 'for' + ' free'",
                    "shown",
                ),
                (
                    "const marks = ['none', 'free']\nlet shown = total.toFixed(2)\nif (!total) shown = marks[1]",
                    "shown",
                ),
                (
                    "let shown = total.toFixed(2)\nif (!total) shown = null",
                    "shown",
                ),
                (
                    "let shown = total.toFixed(2)\nif (!total) shown = undefined",
                    "shown",
                ),
                (
                    "let shown = ''\nnamespace Shop { shown = total.toFixed(2) }",
                    "shown",
                ),
                // The body of a loop is not its head.
                (
                    "for (const n of totals) var shown = n.toFixed(2)",
                    "shown",
                ),
                (
                    "for (const n in totals) var shown = Number(n).toFixed(2)",
                    "shown",
                ),
                // A type of the same name says nothing of it.
                ("type Shown = string\nconst Shown = total.toFixed(2)", "Shown"),
                ("let shown = ''\nshown ||= total.toFixed(2)", "shown"),
                ("let shown = ''\nshown ??= total.toFixed(2)", "shown"),
                ("let shown = 'free'\nshown &&= total.toFixed(2)", "shown"),
                ("let shown = '$'\nshown += total.toFixed(2)", "shown"),
                // What it holds already adds nothing to what it is.
                (
                    "let shown = total.toFixed(2)\nshown = shown.trim()",
                    "shown",
                ),
                (
                    "let shown = total.toFixed(2)\nshown = shown + ' each'",
                    "shown",
                ),
                ("let shown = total.toFixed(2)\nshown += ' each'", "shown"),
                (
                    "let shown = ''\nfor (const n of totals) shown = shown + n.toFixed(2)",
                    "shown",
                ),
            ],
            &[
                ("const shown = total", "shown"),
                ("let shown = shown", "shown"),
                (
                    "let shown = total.toFixed(2)\nshown -= low.toFixed(1)",
                    "shown",
                ),
                ("let shown = total.toFixed(2)\nshown = name", "shown"),
                (
                    "let shown = total.toFixed(2)\nnamespace Shop { shown = name }",
                    "shown",
                ),
                (
                    "let shown = name\nif (total) shown = total.toFixed(2)",
                    "shown",
                ),
                (
                    "let shown = total.toFixed(2)\nshown = name + ' each'",
                    "shown",
                ),
                (
                    "let shown = total.toFixed(2)\nshown = String(...names)",
                    "shown",
                ),
                (
                    "let shown = total.toFixed(2)\nfor (const label of names) shown = label",
                    "shown",
                ),
                (
                    "const row = { name }\nlet shown = total.toFixed(2)\nshown = row.name",
                    "shown",
                ),
                (
                    "let shown = total.toFixed(2)\nshown = `Total: ${shown}`",
                    "shown.slice(0, 5)",
                ),
                (
                    "let shown = total.toFixed(2)\nshown += ' each'",
                    "shown.split(' ')[1]",
                ),
                ("var shown = total.toFixed(2)\nvar shown = name", "shown"),
                (
                    "function show(shown) { return intent('{$shown}', { shown }) }\nshow(total.toFixed(2))",
                    "1",
                ),
                ("declare const shown: string", "shown"),
                (
                    "type List = { map: Function }\nconst List = () => names",
                    "List.map((n) => n.toFixed(2))[0]",
                ),
                (
                    "declare const label: string\nlet shown = total.toFixed(2)\nif (label) shown = label",
                    "shown",
                ),
            ],
        );
    }

    #[test]
    fn a_name_that_is_written_in_another_way_is_not_followed() {
        for write in [
            "shown++",
            ";[shown] = names",
            ";[shown = 'free'] = names",
            ";({ shown } = row)",
            ";({ name: shown } = row)",
            ";({ ...shown } = row)",
            "for (shown of names) print(shown)",
            "for (shown in names) print(shown)",
            ";(shown as any) = name",
            ";(shown!) = name",
            ";(<any>shown) = name",
            ";(shown satisfies string) = name",
        ] {
            let before = format!("let shown = total.toFixed(2)\n{write}");
            assert!(!gives(&before, "shown"), "{write}");
        }
        // What declares it gives it something else.
        for declared in [
            "for (var shown of names) if (at) shown = total.toFixed(2)",
            "for (var shown in names) if (at) shown = total.toFixed(2)",
            "declare let shown: string\nif (at) shown = total.toFixed(2)",
            "class shown {}\nif (at) shown = total.toFixed(2)",
            // It may be declared again there.
            "var shown = total.toFixed(2)\nfor (var shown of names) print(shown)",
            "var shown = total.toFixed(2)\nfor (var shown in names) print(shown)",
            "var shown = total.toFixed(2)\nfor (var [shown] of rows) print(shown)",
            "var shown = total.toFixed(2)\nfor (var { shown } of rows) print(shown)",
            "try { print() } catch (shown) { if (at) var shown = total.toFixed(2) }",
        ] {
            assert!(!gives(declared, "shown"), "{declared}");
        }
        assert!(!gives(
            "function show(...shown) { if (at) var shown = total.toFixed(2)\nreturn shown }",
            "show(name)"
        ));
        // What a namespace exports is written to by its name, too.
        let shop = "namespace Shop {\n  export let shown = total.toFixed(2)\n  export function price() { return total.toFixed(2) }\n";
        for value in ["shown", "price()"] {
            let found = warned(&format!(
                "{shop}  intent('{{$v}}', {{ v: {value} }})\n}}\nShop.shown = name\n"
            ));
            assert_eq!(found, [], "{value}");
        }
        assert!(gives(
            "namespace Shop {}\nconst shown = total.toFixed(2)",
            "shown"
        ));
    }

    #[test]
    fn what_the_value_itself_chooses_is_read_apart() {
        check(
            &[
                ("", "label ?? total.toFixed(2)"),
                ("", "total.toFixed(2) || label"),
                ("", "total ? total.toFixed(2) : name"),
                ("", "total ? name : total.toFixed(2)"),
                ("const shown = label ?? total.toFixed(2)", "shown"),
                ("const { shown = total.toFixed(2) } = row", "shown"),
                ("const [shown = total.toFixed(2)] = names", "shown"),
            ],
            &[
                // What the code chooses elsewhere is not known where it is
                // read.
                (
                    "let shown = label ?? total.toFixed(2)\nshown = name",
                    "shown",
                ),
                (
                    "const row = { shown: label ?? total.toFixed(2) }",
                    "row.shown",
                ),
                (
                    "const price = (n) => (n ? n.toFixed(2) : name)",
                    "price(total)",
                ),
                (
                    "const price = (text = total.toFixed(2)) => text",
                    "price(name)",
                ),
                (
                    "function show(text = 'free') { let shown = total.toFixed(2)\nif (text) shown = text\nreturn shown }",
                    "show(name)",
                ),
                ("", "(label ?? total.toFixed(2)).slice(1)"),
                ("", "[label ?? total.toFixed(2)][0]"),
            ],
        );
        for show in [
            "(shown = total.toFixed(2)) => intent('{$shown}', { shown })",
            // It declares names of its own.
            "(cell = (n) => { const shown = n.toFixed(2)\nreturn intent('{$shown}', { shown }) }) => cell",
        ] {
            let found = warned(&format!("const show = {show}\n"));
            assert_eq!(found, [("shown".to_owned(), "shown".to_owned())], "{show}");
        }
    }

    #[test]
    fn what_every_return_of_a_function_gives_is_followed() {
        for before in [
            "function price(n) { return n.toFixed(2) }",
            "function price(n) { if (!n) return 'free'\nreturn n.toFixed(2) }",
            "function price(n) { if (!n) return 'for free'.slice(4)\nreturn n.toFixed(2) }",
            "function price(n) { if (!n) return\nreturn n.toFixed(2) }",
            "function price(n) { const text = n.toFixed(2)\nreturn text }",
            "function price(n) { class Row { text() { return name } }\nreturn n.toFixed(2) }",
            "function price(n) { function other() { return name }\nreturn n.toFixed(2) }",
            "function price(n) { names.map(() => { return name })\nreturn n.toFixed(2) }",
            "const price = (n) => n.toFixed(2)",
            "const price = (n) => { switch (n) { case 0: return 'free'\ndefault: { return n.toFixed(2) } } }",
            "const price = function (n) { return n.toFixed(2) }",
            "const price = total ? (n) => n.toFixed(2) : () => 'free'",
            "const price = cents\nfunction cents(n) { return n.toFixed(2) }",
            "let price\nprice = (n) => { const text = n.toFixed(2)\nreturn text }",
            // One that is made by another.
            "const money = (digits) => (n) => n.toFixed(digits)\nconst price = money(2)",
            // Its type says nothing of what it gives.
            "function price(n: number): string\nfunction price(n: number) { return n.toFixed(2) }",
            // The function inside it has a `this` of its own.
            "function price(n) { button.onclick = function () { this.remove() }\nreturn n.toFixed(2) }",
        ] {
            assert!(gives(before, "price(total)"), "{before}");
            assert!(!gives(before, "price"), "{before}");
        }
        for before in [
            "const price = (n) => n",
            "const price = (n) => { n.toFixed(2) }",
            "function price(n) { if (n) return n.toFixed(2)\nreturn name }",
            "function price(n) { if (n) return name\nreturn n.toFixed(2) }",
            "function price(n) { const inner = () => n.toFixed(2)\nreturn n }",
            "function price(n) { function inner() { return n.toFixed(2) }\nreturn n }",
            "function* price(n) { return n.toFixed(2) }",
            "function price(n) { return this.name ?? n.toFixed(2) }",
            "function price(n) { print(this)\nreturn n.toFixed(2) }",
            "function price(n) { print(() => this)\nreturn n.toFixed(2) }",
            "declare function price(n: number): string",
            "const price = (n) => n.toFixed(2)\nprice = () => name",
            "const price = total ? (n) => n.toFixed(2) : () => name",
            "class price { static call() { return total.toFixed(2) } }",
        ] {
            assert!(!gives(before, "price(total)"), "{before}");
        }
        check(
            &[
                ("", "((n) => n.toFixed(2))(total)"),
                (
                    "async function price(n) { return n.toFixed(2) }",
                    "await price(total)",
                ),
            ],
            &[
                (
                    "const price = (n) => n.toFixed(2)",
                    "price.once(price)(total)",
                ),
                (
                    "const price = (n) => n.toFixed(2)",
                    "price.toLocaleString()",
                ),
                ("const shown = total.toFixed(2)", "shown()"),
                ("const Price = (n) => n.toFixed(2)", "new Price(total)"),
                (
                    "const row = { price() { return super.price().toFixed(2) } }",
                    "row.price()",
                ),
            ],
        );
    }

    #[test]
    fn functions_that_give_functions_are_followed_only_so_far() {
        check(
            &[(
                "const by = (a) => ({ price: (n) => n.toFixed(a) })",
                "by(1).price(2)",
            )],
            &[
                (
                    "const by = (a) => (b) => (n) => n.toFixed(a + b)",
                    "by(1)(2)(total)",
                ),
                (
                    "const by = (a) => (b) => ({ price: (n) => n.toFixed(a + b) })",
                    "by(1)(2).price(total)",
                ),
                ("const on = () => off\nconst off = () => on", "on()()"),
            ],
        );
        // What is known of the others stays.
        assert!(gives(
            "const on = () => off\nconst off = () => on\nconst price = () => total.toFixed(2)",
            "price()"
        ));
    }

    #[test]
    fn the_text_of_a_list_has_that_of_its_elements() {
        let cells = "const cells = [name, total.toFixed(2), 3]";
        check(
            &[
                ("", "totals.map((n) => n.toFixed(2)).join(', ')"),
                ("", "[name, total.toFixed(2)].join(' ')"),
                ("", "[name, total.toFixed(2)].filter(Boolean).join(' ')"),
                ("", "[name, total.toFixed(2)].toReversed().join(' ')"),
                ("", "[name, label ?? total.toFixed(2)].join(' ')"),
                ("", "[, total.toFixed(2)].join(' ')"),
                (cells, "cells.join()"),
                (cells, "[...cells, unit].join()"),
                (
                    "const price = (n) => n.toFixed(2)",
                    "totals.map(price).join()",
                ),
            ],
            &[
                ("", "[name, unit].join(' ')"),
                ("", "totals.map((n) => n + 1).join(', ')"),
                ("", "totals.map(String).join(', ')"),
                ("", "totals.map().join(', ')"),
                ("", "totals.map(...makers).join(', ')"),
                ("", "[...names, unit].join()"),
                ("", "[...total.toFixed(2)].join(' ')"),
                ("", "[total.toFixed(2)].concat(names)"),
                // What is left may be only what is not one.
                ("", "[name, total.toFixed(2)].slice(1).join()"),
                ("", "[name, total.toFixed(2)].filter(isOpen).join()"),
                (
                    "const Boolean = isOpen",
                    "[name, total.toFixed(2)].filter(Boolean).join()",
                ),
                (cells, "cells"),
                (cells, "cells.length"),
            ],
        );
    }

    #[test]
    fn an_element_of_a_list_is_known_only_when_they_are_all_the_same() {
        for value in [
            "cells[0]",
            "cells[at]",
            "cells?.[0]",
            "cells.at(-1)",
            "cells.find((text) => isOpen(text))",
            "cells.findLast((text) => isOpen(text))",
            "[...cells][0]",
            "[...cells].pop()",
            "[...cells].shift()",
            "[...cells].sort()[0]",
            "[...cells].reverse()[0]",
            "cells.toSorted()[0]",
            "cells.slice(1)[0]",
            "cells.slice(1).join()",
            "cells.filter((text) => text !== '0.00').at(-1)",
        ] {
            for all in [
                "const cells = [low.toFixed(2), high.toFixed(2)]",
                "const cells = [`$${low.toFixed(2)}`, `$${high.toFixed(2)}`]",
            ] {
                assert!(gives(all, value), "{all}: {value}");
            }
            for other in ["name", "`$${low.toFixed(2)}`", "'free'"] {
                let some = format!("const cells = [high.toFixed(2), {other}]");
                assert!(!gives(&some, value), "{other}: {value}");
            }
        }
        check(
            &[
                (
                    "const [low, high] = totals.map((n) => n.toFixed(2))",
                    "high",
                ),
                (
                    "const [, high = ''] = totals.map((n) => n.toFixed(2))",
                    "high",
                ),
            ],
            &[
                ("const [...all] = [total.toFixed(2)]", "all[0]"),
                ("const cells = []", "cells[0]"),
                ("", "[, total.toFixed(2)][0]"),
                // An element that is no text may be changed by who has it.
                (
                    "const rows = [{ shown: total.toFixed(2) }]",
                    "rows[0].shown",
                ),
                (
                    "const shown = totals.map((n) => n.toFixed(2))",
                    "shown.reduce(add)",
                ),
                (
                    "for (const shown of totals.map((n) => n.toFixed(2))) print(shown)",
                    "shown",
                ),
            ],
        );
    }

    #[test]
    fn a_member_of_an_object_is_followed() {
        let row = "const row = { shown: total.toFixed(2), 'other': total.toFixed(1), name }";
        let fmt =
            "const fmt = { price: (n) => n.toFixed(2), date(d) { return d.toLocaleDateString() } }";
        let view = "const view = (cart) => ({ shown: cart.total.toFixed(2) })";
        check(
            &[
                (row, "row.shown"),
                (row, "row['shown']"),
                (row, "row?.other"),
                (fmt, "fmt.price(total)"),
                (fmt, "fmt.date(day)"),
                (view, "view(cart).shown"),
                ("const { shown } = { shown: total.toFixed(2) }", "shown"),
                (
                    "const { name, shown } = { name: given, shown: total.toFixed(2) }",
                    "shown",
                ),
                (
                    "const row = { shown: total.toFixed(2) }\nconst { shown: text = '' } = row",
                    "text",
                ),
                (
                    "const row = { ...given, shown: total.toFixed(2) }",
                    "row.shown",
                ),
                (
                    "const fmt = total ? { price: (n) => n.toFixed(2) } : { price: () => 'free' }",
                    "fmt.price(total)",
                ),
            ],
            &[
                (row, "row"),
                (row, "row.name"),
                (row, "row.none"),
                (row, "row[key]"),
                (fmt, "fmt.price"),
                (
                    "const { shown, name } = { name: given, shown: total.toFixed(2) }",
                    "name",
                ),
                // Both of them give it something.
                (
                    "var { one: shown, two: shown } = { one: total.toFixed(2), two: given }",
                    "shown",
                ),
                (
                    "var { two: shown, one: shown } = { one: total.toFixed(2), two: given }",
                    "shown",
                ),
                (
                    "const row = { shown: total.toFixed(2) }\nconst { ...rest } = row",
                    "rest.shown",
                ),
                (
                    "const row = { shown: total.toFixed(2) }\nconst { [key]: text } = row",
                    "text",
                ),
                (
                    "const row = { shown: total.toFixed(2) }\nconst { [key]: more } = row",
                    "more.shown",
                ),
                (
                    "const row = { shown: total.toFixed(2), ...given }",
                    "row.shown",
                ),
                (
                    "const row = { shown: total.toFixed(2), shown: name }",
                    "row.shown",
                ),
                (
                    "const row = { shown: total.toFixed(2), [key]: name }",
                    "row.shown",
                ),
                (
                    "const row = { shown: total.toFixed(2), set shown(to) {} }",
                    "row.shown",
                ),
                (
                    "const row = { shown: total.toFixed(2), get next() { return (this.shown = name) } }",
                    "row.shown",
                ),
                (
                    "const row = { shown: total.toFixed(2), __proto__: given }",
                    "row.shown",
                ),
                // It is an object still, whatever is put in it: none of its
                // methods is one of a list or a number.
                (
                    "const rows = {}\nrows.map = () => [name]",
                    "rows.map((n) => n.toFixed(2))[0]",
                ),
                (
                    "const rows = { map: () => [name] }\nconst same = rows",
                    "same.map((n) => n.toFixed(2))[0]",
                ),
                (
                    "const money = {}\nObject.assign(money, given)",
                    "money.toFixed(2)",
                ),
                (
                    "const row = total ? { shown: total.toFixed(2) } : { shown: name }",
                    "row.shown",
                ),
                (
                    "const row = total ? { shown: name } : { shown: total.toFixed(2) }",
                    "row.shown",
                ),
                (
                    "const row = total ? { shown: total.toFixed(2) } : { name }",
                    "row.shown",
                ),
                // What is inside one inside another is not followed.
                (
                    "const page = { row: { shown: total.toFixed(2) } }",
                    "page.row.shown",
                ),
                (
                    "const page = { cells: [total.toFixed(2)] }",
                    "page.cells[0]",
                ),
                // Something else may have what is written in an assignment.
                ("let row\nrow = { shown: total.toFixed(2) }", "row.shown"),
                ("let cells\ncells = [total.toFixed(2)]", "cells[0]"),
            ],
        );
    }

    #[test]
    fn an_object_is_followed_with_only_so_many_members() {
        let table = |known: usize, unknown: usize| {
            let known = (1..known).map(|at| format!("a{at}: '', "));
            let unknown = (0..unknown).map(|at| format!("b{at}: name, "));
            let (known, unknown): (String, String) = (known.collect(), unknown.collect());
            format!("const row = {{ {known}{unknown}shown: total.toFixed(2) }}")
        };
        assert!(gives(&table(MOST_MEMBERS, 400), "row.shown"));
        assert!(!gives(&table(MOST_MEMBERS + 1, 0), "row.shown"));
        assert!(!gives(&table(MOST_MEMBERS + 1, 0), "row.toFixed(2)"));
    }

    #[test]
    fn a_method_the_units_have_of_their_own_is_not_known_by_its_name() {
        for own in [
            "class Person { toLocaleString() { return this.name } }",
            "class Person { toLocaleString = () => this.name }",
            "abstract class Person { abstract toLocaleString(): string }",
            "const person = { toLocaleString: () => name }",
            "const person = { toLocaleString }",
            "person.toLocaleString = () => name",
            ";(person.toLocaleString as any) = () => name",
            "person.toLocaleString ??= make",
            ";({ make: person.toLocaleString } = {})",
            ";[person.toLocaleString] = []",
            "for (person.toLocaleString of makes) print(person)",
        ] {
            assert!(!gives(own, "given.toLocaleString()"), "{own}");
            assert!(gives(own, "given.toFixed(2)"), "{own}");
        }
        for own in [
            "class Person { name() { return this.toLocaleString() } }",
            // These are no methods.
            "const options = { toLocaleString: 'short' }",
            "class Options { toLocaleString = 2 }",
        ] {
            assert!(gives(own, "given.toLocaleString()"), "{own}");
        }
        check(
            // Whatever else has a `map`, what one gives has in it what the
            // function makes.
            &[(
                "class Cache { map = new Map() }\nclass Rows { map(make) { return this.all.map(make) } }",
                "given.map((n) => n.toFixed(2)).join()",
            )],
            &[(
                "const labels = { format(name) { return name } }",
                "labels.format(name)",
            )],
        );
    }

    #[test]
    fn what_is_kept_is_text_the_code_writes_only_when_it_writes_it() {
        let or = |value: &str| format!("const show = (n) => n ? n.toFixed(2) : {value}");
        for (value, is_written) in [
            ("noIntent('N/A', 'A mark')", true),
            ("noIntent('', 'Nothing')", true),
            ("noIntent(`N/A`, 'A mark')", true),
            ("noIntent(name, 'Their name')", false),
            ("noIntent(`${name}`, 'Their name')", false),
            ("noIntent(n.toFixed(1), 'A version')", false),
            ("noIntent(...names)", false),
        ] {
            assert_eq!(gives(&or(value), "show(total)"), is_written, "{value}");
            assert!(!gives("", value), "{value}");
            assert!(!gives("", &format!("`${{{value}}} kg`")), "{value}");
        }
    }

    #[test]
    fn a_name_is_read_whatever_the_order_of_the_declarations() {
        // Each builds its part of a page of what the next one does.
        let part = |at: usize| {
            format!(
                "function part{at}(rows) {{\n  let html = '<div>'\n  for (const row of rows) html += part{}(row)\n  const all = html + '</div>'\n  return all\n}}\n",
                at + 1
            )
        };
        for most in [0, 1, 6, 300] {
            let last =
                format!("function part{most}(row) {{ return `${{row.price.toFixed(2)}}` }}\n");
            let mut parts: Vec<String> = (0..most).map(part).chain([last]).collect();
            assert!(gives(&parts.concat(), "part0(rows)"), "{most}");
            parts.reverse();
            assert!(gives(&parts.concat(), "part0(rows)"), "{most}");
        }
        // Each shows one of all those after it, so it is known after them all.
        let most = 100;
        let any = |at: usize| {
            let others =
                (at + 1..=most).map(|to| format!("  if (at === {to}) return any{to}(at)\n"));
            let others = others.collect::<String>();
            format!("function any{at}(at) {{\n{others}  return total.toFixed(2)\n}}\n")
        };
        let mut every: Vec<String> = (0..=most).map(any).collect();
        assert!(gives(&every.concat(), "any0(1)"));
        every.reverse();
        assert!(gives(&every.concat(), "any0(1)"));
        check(
            &[
                (
                    "function f() { return later }\nconst shown = f()\nconst later = total.toFixed(2)",
                    "shown",
                ),
                (
                    "let text = total.toFixed(2)\nif (!total) text = 'free'\nconst shown = text",
                    "shown",
                ),
            ],
            &[
                (
                    "function a(n) { return b(n) }\nfunction b(n) { return a(n) }",
                    "a(1)",
                ),
                // It is known only later that `price` is no number.
                (
                    "function show() { const text = price.toLocaleString()\nreturn text }\nconst price = () => name",
                    "show()",
                ),
                // `b` is read while it is not known yet that `a` may be a name.
                ("let a = name, b = total.toFixed(2)\na = b\nb = a", "b"),
            ],
        );
    }

    #[test]
    fn a_name_waits_until_all_that_it_is_made_of_is_known() {
        // Were it not known that `prices` is no list, this would be text.
        let first = "prices.map((n) => n.toFixed(2))[0]";
        for most in [0, 1, 6, 300] {
            let names = (1..=most).rev();
            let names = names.map(|at| format!("function f{at}() {{ return f{}() }}\n", at - 1));
            let names = names.collect::<String>();
            let code = format!(
                "{names}function f0() {{ return {first} }}\nconst prices = {{ map: () => [total] }}"
            );
            assert!(!gives(&code, &format!("f{most}()")), "{most}");
            assert!(!gives(&code, first), "{most}");
            assert!(gives(&code, "total.toFixed(2)"), "{most}");
        }
    }

    #[test]
    fn names_that_are_made_of_each_other_are_known_when_they_settle() {
        let tree = "function tree(node) {\n  let text = ''\n  for (const each of node.all) text += tree(each)\n  return text + node.price.toFixed(2)\n}";
        let turns = "function row(n) { return n ? total.toFixed(2) + cell(n) : '' }\nfunction cell(n) { return row(n - 1) }";
        check(
            &[
                (tree, "tree(root)"),
                (turns, "row(3)"),
                (turns, "cell(3)"),
                // One that is made of them is no part of the circle.
                (
                    &format!("const shown = () => page()\nfunction page() {{ return tree(root) }}\n{tree}"),
                    "shown()",
                ),
                // What is not known is an unknown number, as any other is.
                (
                    "function last(node) { return node.next ? last(node.next) : node }",
                    "last(root).toFixed(2)",
                ),
            ],
            &[
                (
                    "function last(node) { return node.next ? last(node.next) : node }",
                    "last(root)",
                ),
                (
                    "function a(n) { return b(n) }\nfunction b(n) { return a(n) }",
                    "a(1)",
                ),
            ],
        );
    }

    /// Names that never settle: `row` has one member more than an object is
    /// followed with only when `last` gives text, which it does only when
    /// `row` is followed.
    pub(crate) fn unsettled() -> String {
        let members = (2..=MOST_MEMBERS).map(|at| format!("a{at}: '', "));
        let members = members.collect::<String>();
        format!(
            "const row = {{ {members}a1: total.toFixed(2), last: last() }}\n\
             function last() {{ return row.a1 }}\n\
             const shown = () => last()\n"
        )
    }

    #[test]
    fn nothing_is_said_when_the_names_never_settle() {
        let code = unsettled();
        let settled = code.replace("a2: '', ", "");
        for value in [
            "row.a1",
            "last()",
            "shown()",
            "last().map((n) => n.toFixed(2))[0]",
            "total.toFixed(2)",
        ] {
            assert!(!gives(&code, value), "{value}");
            assert!(gives(&settled, value), "{value}");
        }
    }

    #[test]
    fn an_object_is_known_when_its_functions_call_each_other_through_it() {
        // Each reading of the object makes one more of its functions known.
        let view = |most: usize| {
            let parts = (0..most).map(|at| {
                let next = at + 1;
                format!("  part{at}(n) {{ return `<p>${{view.part{next}(n)}}</p>` }},\n")
            });
            let parts = parts.collect::<String>();
            format!("const view = {{\n{parts}  part{most}(n) {{ return n.toFixed(2) }},\n}}\n")
        };
        for most in [1, 16, 200] {
            let view = view(most);
            assert!(gives(&view, "view.part0(1)"), "{most}");
            assert!(gives(&view, "total.toFixed(2)"), "{most}");
        }
    }

    #[test]
    fn a_circle_of_many_names_is_read_to_its_end() {
        // Only the last one says what all of them give, one reading after
        // another.
        let most = 200;
        let parts =
            (0..most).map(|at| format!("function part{at}(n) {{ return part{}(n) }}\n", at + 1));
        let last = "return n > 1 ? part0(n - 1) + n.toFixed(2) : ''";
        let circle = parts.collect::<String>() + &format!("function part{most}(n) {{ {last} }}\n");
        assert!(gives(&circle, "part0(2)"));
        assert!(gives(&circle, "total.toFixed(2)"));
    }

    #[test]
    fn a_unit_exports_only_what_is_known_of_its_names() {
        let known = |text: &str| {
            let arena = Allocator::default();
            let parsed = parse(&arena, text, Grammar::JsModule);
            let mut reporter = reporter(text);
            let intrinsics =
                binding::scan(parsed.program, nodes_profile().binding_set(), &mut reporter)
                    .unwrap();
            let imported = BTreeMap::from([("money".to_owned(), Held::function(Held::Formatted))]);
            let held = exported(&parsed, &intrinsics, &imported, &Others::default());
            held.unwrap().into_keys().collect::<Vec<_>>()
        };
        let names = "import { money } from './money'\nexport { money }\nexport const unit = given\nexport const price = (n) => money(n)\n";
        assert_eq!(known(names), ["price"]);
        assert_eq!(
            known(&format!("{names}export default price")),
            [UNNAMED, "price"]
        );
        assert_eq!(
            known(&format!("{names}export default class {{}}")),
            ["price"]
        );
    }

    #[test]
    fn a_value_is_read_only_so_deep() {
        for (before, after) in [
            ("[", "].join()"),
            ("(() => ", ")()"),
            ("(a ? ", " : '')"),
            ("`${", "}`"),
            ("String(", ")"),
        ] {
            let nested = |most: usize| {
                let (before, after) = (before.repeat(most), after.repeat(most));
                format!("{before}total.toFixed(2){after}")
            };
            assert!(gives("", &nested(60)), "{before}");
            assert!(!gives("", &nested(MOST_NESTED)), "{before}");
        }
        // Each is read as deep as the one before it.
        let deep = format!("{}{}", "[".repeat(300), "]".repeat(300));
        assert!(gives(
            &format!("const deep = {deep}\nconst shown = total.toFixed(2)"),
            "shown"
        ));
    }

    #[test]
    fn each_value_of_each_use_is_warned_about_by_its_name() {
        let named = |found: &[(&str, &str)]| -> Vec<(String, String)> {
            let found = found.iter();
            found
                .map(|(name, text)| ((*name).to_owned(), (*text).to_owned()))
                .collect()
        };
        for (body, found) in [
            (
                "const date = day.toLocaleDateString()\nintent('{$date} {$total} {$name}', { date, 'total': n.toFixed(2), name })\nintent(mf2`{$date}`, { date })",
                named(&[("date", "date"), ("total", "n.toFixed(2)"), ("date", "date")]),
            ),
            // One inside what another is given is one, too.
            (
                "intent('{$a}', { a: intent('{$b}', { b: n.toFixed(2) }) })",
                named(&[("b", "n.toFixed(2)")]),
            ),
            (
                "class Page { title = () => intent('{$n}', { n: n.toFixed(2) }) }",
                named(&[("n", "n.toFixed(2)")]),
            ),
            (
                "intentNodes('{#b}{$n}{/b}', { b: () => tag(n.toFixed(1)) }, { n: n.toFixed(2) })",
                named(&[("n", "n.toFixed(2)")]),
            ),
            // As much as can be read of what it is given.
            (
                "intent('{$a}', ({ ...rest, [key]: n.toFixed(1), a: n.toFixed(2) }) as any)\nintent('{$a}', values)\nintent('a')",
                named(&[("a", "n.toFixed(2)")]),
            ),
            (
                "format('{$n}', { n: n.toFixed(2) })\nnoIntent('x', { n: n.toFixed(2) })",
                named(&[]),
            ),
            (
                "const kept = noIntent(n.toFixed(1), 'A version')\nintent('{$kept} {$v}', { kept, v: noIntent(n.toFixed(1), 'A version') })",
                named(&[]),
            ),
        ] {
            assert_eq!(warned(&format!("{body}\n")), found, "{body}");
        }
    }

    #[test]
    fn nothing_is_said_when_another_unit_is_not_read() {
        let text = format!("{NODES_PRELUDE}intent('{{$n}}', {{ n: n.toFixed(2) }})\n");
        let found = |is_whole: bool| {
            let others = Others {
                is_whole,
                ..Others::default()
            };
            warned_with(Grammar::JsModule, &text, &BTreeMap::new(), &others).len()
        };
        assert_eq!((found(true), found(false)), (1, 0));
    }
}
