// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! What one unit says about DOM receivers before any path is followed.
//!
//! The survey reads the whole unit once and records what does not depend on
//! control flow: which calls are admitted origins, which `const` bindings
//! hold them and through how many aliases, which functions capture them,
//! which functions are dynamically scoped, and every write to a sink, an
//! assignment to `textContent`, `innerText` or one of the four attribute
//! properties or a `setAttribute` call naming one of the four attributes,
//! with what its receiver and value are. Whether a receiver's evidence still
//! holds where it is written is the flow analysis's question, asked only of
//! the functions that need it.
//!
//! Text shown where the profile localizes none would be left as written, so
//! the survey records it too, for the analysis to stop there: a value
//! written to a sink of a receiver with no known origin, and one shown
//! through a DOM API outside the profile, such as `alert()` or `append()`.
//! Explicit authoring, a value traced to it, a literal without a letter, and
//! a number leave no text as written wherever they are shown. Markup written
//! where it is shown, as at `innerHTML`, is read as a reader sees it: each
//! text in it is recorded, and each value put in it.

use std::collections::{BTreeMap, BTreeSet};

use intlify_authoring::Detail;
use oxc_ast::ast::{
    Argument, ArrowFunctionExpression, AssignmentExpression, AssignmentOperator, AssignmentTarget,
    BinaryOperator, BindingPattern, CallExpression, Class, Declaration, ExportNamedDeclaration,
    Expression, ForOfStatement, ForStatementLeft, Function, IdentifierReference, LogicalOperator,
    NewExpression, Program, TSModuleDeclaration, VariableDeclarationKind, VariableDeclarator,
    WithStatement,
};
use oxc_ast_visit::{walk, Visit};
use oxc_semantic::{ScopeFlags, Scoping, SymbolFlags, SymbolId};
use oxc_span::{GetSpan, Span};

use crate::binding::{Intrinsic, IntrinsicSymbols};
use crate::cooked::{cook_static, CookFailure, Cooked};
use crate::detail;
use crate::limits::JsAuthoringLimits;
use crate::markup::written::{Reading, WrittenMarkup};
use crate::profile::{
    markup_property, shown_attribute, shown_property, sink_attribute, sink_property,
    TEXT_CONTENT_USAGE,
};
use crate::syntax::{shows_no_text, static_literal, static_string, transparent};
use crate::undecided::{quiet_attribute, COMPOSITIONS};

use super::traced::Traces;

/// A function-like scope, or the program, by its span.
pub(super) type Key = (u32, u32);

pub(super) const fn key(span: Span) -> Key {
    (span.start, span.end)
}

/// Why a receiver with a known DOM origin has no evidence to follow.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Unestablished {
    /// It is reached through `let`, `var`, a script's top level, or an alias
    /// made in another function.
    Binding,
    /// It is used in another function than the one that made it.
    Captured,
    /// Its origin call does not take exactly one static string.
    Argument,
    /// Its origin is in a dynamically scoped function.
    DynamicScope,
}

impl Unestablished {
    pub(super) fn detail(self) -> Detail {
        match self {
            Self::Binding => detail::receiver_binding_unsupported(),
            Self::Captured => detail::receiver_captured(),
            Self::Argument => detail::origin_argument_unsupported(),
            Self::DynamicScope => detail::origin_scope_dynamic(),
        }
    }
}

/// What a binding holding a DOM receiver is known to be.
#[derive(Debug, Clone, Copy)]
pub(super) enum Tracking {
    /// A `const` followed from an admitted origin, `depth` aliases away.
    Tracked {
        origin: usize,
        root: Key,
        depth: u64,
    },
    /// A binding with a known origin the tracer does not follow.
    Unestablished(Unestablished),
    /// An alias past the bound on alias chains.
    AliasChain,
}

/// The receiver of one write to a sink.
#[derive(Debug, Clone, Copy)]
pub(super) enum Receiver {
    /// The origin call itself, which needs no path to hold.
    Direct { root: Key },
    /// A followed binding in the same function.
    Tracked { origin: usize },
    /// A known origin without evidence to follow.
    Unestablished(Unestablished),
    /// An alias past the bound on alias chains.
    AliasChain,
    /// Something with no known origin, such as a parameter or `this.el`.
    Unknown,
}

/// One literal branch of a conditional value, decoded.
#[derive(Debug)]
pub(super) struct Branch {
    pub(super) span: Span,
    pub(super) cooked: Result<Cooked, CookFailure>,
}

/// The value written to one sink.
#[derive(Debug)]
pub(super) enum Value {
    /// A string or a template without substitutions, decoded.
    Literal {
        span: Span,
        cooked: Result<Cooked, CookFailure>,
    },
    /// A conditional or logical expression each branch of which is a
    /// literal, an explicit `intent()` or `noIntent()`, or such an
    /// expression: its literal branches, in source order. The explicit
    /// branches are left to their recognizer.
    Conditional(Vec<Branch>),
    /// An `mf2` tag, which declares a message rather than being one to show.
    Descriptor(Span),
    /// Anything else: where it is written, and where the expression is
    /// written inside its transparent wrappers, such as parentheses or `as`.
    Dynamic { span: Span, inner: Span },
}

/// One write to a sink of a receiver with a known DOM origin, or of one
/// without that only an element can be.
#[derive(Debug)]
pub(super) struct Candidate {
    /// The assignment, or the `setAttribute` call.
    pub(super) assignment: Span,
    pub(super) receiver: Receiver,
    /// Where the value is written, with its transparent wrappers.
    pub(super) written: Span,
    pub(super) value: Value,
    pub(super) compound: bool,
    /// The usage of the text written there.
    pub(super) usage: &'static str,
}

/// One admitted origin call.
#[derive(Debug, Clone, Copy)]
pub(super) struct Origin {
    pub(super) root: Key,
    /// Whether each call makes a new element, as `document.createElement()`
    /// does. A query can find an element some earlier code already reached.
    pub(super) fresh: bool,
}

/// Everything the survey found.
#[derive(Debug, Default)]
pub(super) struct Survey {
    pub(super) origins: Vec<Origin>,
    pub(super) bindings: BTreeMap<SymbolId, Tracking>,
    /// The origins each function-like scope refers to from inside it.
    pub(super) captures: BTreeMap<Key, BTreeSet<usize>>,
    /// The origins captured by function declarations each scope owns, at
    /// any block depth, which take effect where the scope starts.
    pub(super) hoisted: BTreeMap<Key, BTreeSet<usize>>,
    /// Each function-like scope's enclosing one.
    pub(super) parents: BTreeMap<Key, Key>,
    /// Scopes containing a `with` statement or a sloppy direct `eval`.
    pub(super) dynamic: BTreeSet<Key>,
    /// Bindings a module exports, which other modules can reach.
    pub(super) exported: BTreeSet<SymbolId>,
    pub(super) candidates: Vec<Candidate>,
    /// Literals with text in them, written to a sink of a receiver with no
    /// known origin.
    pub(super) outside_profile: u64,
    /// Values shown through a DOM API outside the profile, in source order.
    pub(super) unfollowed: Vec<Unfollowed>,
    /// Markup written where it is shown, in source order.
    pub(super) markup: Vec<ShownMarkup>,
    /// Each call of an intrinsic whose value is shown as text, whatever it
    /// reads as.
    pub(super) plain: BTreeSet<Key>,
}

/// Markup written where it is shown.
#[derive(Debug)]
pub(super) struct ShownMarkup {
    /// Where it is written, inside its wrappers.
    pub(super) inner: Span,
    /// Each string and each template in it that holds a letter.
    pub(super) strings: Vec<Span>,
    /// Each text in it that is left as written.
    pub(super) texts: Vec<Span>,
    /// Each value in it that no text has and that nothing says is localized,
    /// or is no text.
    pub(super) values: Vec<Unfollowed>,
}

/// A value shown through a DOM API outside the profile, which would be left
/// as written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Unfollowed {
    /// Where it is reported: the value, with its transparent wrappers, or
    /// the assignment that adds it.
    pub(super) span: Span,
    /// Where the value is written inside its wrappers.
    pub(super) inner: Span,
    /// What is shown.
    pub(super) shown: Shown,
    /// Whether it is shown as markup.
    pub(super) as_markup: bool,
}

/// What a DOM API outside the profile shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Shown {
    /// A value, which is left as written.
    Text,
    /// An `mf2` tag, which declares a message rather than being one to show.
    Descriptor,
    /// A value added with an operator such as `+=` to what is shown there,
    /// which builds text from pieces.
    Compound,
}

/// The members of the document that are elements.
const DOCUMENT_ELEMENTS: [&str; 4] = ["activeElement", "body", "documentElement", "head"];

/// The members of the document that are collections of elements.
const DOCUMENT_COLLECTIONS: [&str; 3] = ["forms", "images", "links"];

/// The members of an element that are other elements.
const ELEMENT_RELATIVES: [&str; 6] = [
    "firstElementChild",
    "lastElementChild",
    "nextElementSibling",
    "offsetParent",
    "parentElement",
    "previousElementSibling",
];

/// The methods of the document or an element that find or make an element.
const ELEMENT_QUERIES: [&str; 6] = [
    "cloneNode",
    "closest",
    "createElement",
    "createElementNS",
    "getElementById",
    "querySelector",
];

/// The methods of the document or an element that find a collection of
/// elements.
const COLLECTION_QUERIES: [&str; 5] = [
    "getElementsByClassName",
    "getElementsByName",
    "getElementsByTagName",
    "getElementsByTagNameNS",
    "querySelectorAll",
];

/// The methods whose arguments are each a node or a text to insert.
const INSERTIONS: [&str; 6] = [
    "after",
    "append",
    "before",
    "prepend",
    "replaceChildren",
    "replaceWith",
];

/// The globals that are the page's window, or another one, whose
/// properties are the globals of a page.
const WINDOWS: [&str; 5] = ["globalThis", "parent", "self", "top", "window"];

impl Survey {
    /// Return whether a scope or any scope around it is dynamically scoped.
    pub(super) fn is_dynamic(&self, mut scope: Key) -> bool {
        loop {
            if self.dynamic.contains(&scope) {
                return true;
            }
            match self.parents.get(&scope) {
                Some(&parent) => scope = parent,
                None => return false,
            }
        }
    }
}

/// Survey one unit.
pub(super) fn survey(
    program: &Program<'_>,
    text: &str,
    script: bool,
    scoping: &Scoping,
    intrinsics: &IntrinsicSymbols,
    traces: &Traces,
    limits: &JsAuthoringLimits,
) -> Survey {
    let mut surveyor = Surveyor {
        text,
        script,
        scoping,
        intrinsics,
        traces,
        limits,
        stack: Vec::new(),
        declarations: Vec::new(),
        pass: Pass::Declare,
        documents: BTreeSet::new(),
        elements: BTreeSet::new(),
        collections: BTreeSet::new(),
        nodes: BTreeSet::new(),
        found: Survey::default(),
    };
    // Every binding is known before any use is read: a function written
    // before a declaration still reaches it once it runs. What a `const`
    // holds may depend on one declared after it, so the bindings are read
    // until no more is known of them; each read learns of one binding at
    // least, so the reads end by the number of bindings.
    surveyor.visit_program(program);
    surveyor.pass = Pass::Hold;
    loop {
        let known = surveyor.held();
        surveyor.visit_program(program);
        if surveyor.held() == known {
            break;
        }
    }
    surveyor.pass = Pass::Use;
    surveyor.visit_program(program);
    for (owner, declared) in std::mem::take(&mut surveyor.declarations) {
        if let Some(captured) = surveyor.found.captures.get(&declared).cloned() {
            surveyor
                .found
                .hoisted
                .entry(owner)
                .or_default()
                .extend(captured);
        }
    }
    surveyor.found
}

struct Surveyor<'s> {
    text: &'s str,
    script: bool,
    scoping: &'s Scoping,
    intrinsics: &'s IntrinsicSymbols,
    /// What the unit's bindings hold, for the values traced to explicit
    /// authoring.
    traces: &'s Traces,
    limits: &'s JsAuthoringLimits,
    /// The function-like scopes around the node being read, innermost last.
    stack: Vec<Key>,
    /// Function declarations with the scope that owns them.
    declarations: Vec<(Key, Key)>,
    /// What the pass being made reads.
    pass: Pass,
    /// The `const` bindings that hold the document.
    documents: BTreeSet<SymbolId>,
    /// The `const` bindings that hold an element found through the
    /// document another way than an admitted origin.
    elements: BTreeSet<SymbolId>,
    /// The `const` bindings that hold a collection of elements found
    /// through the document.
    collections: BTreeSet<SymbolId>,
    /// The `const` bindings that hold a node other than an element that
    /// takes what is inserted into it: a fragment or a shadow root.
    nodes: BTreeSet<SymbolId>,
    found: Survey,
}

/// What one pass over a unit reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pass {
    /// Each binding with a known DOM origin.
    Declare,
    /// What each other `const` holds: the document, an element found
    /// through it, a collection of elements, or a node.
    Hold,
    /// Each use, and each write.
    Use,
}

/// What an expression is as a DOM origin.
enum OriginCall {
    Admitted { fresh: bool },
    BadArgument,
}

impl Surveyor<'_> {
    fn current(&self) -> Key {
        *self.stack.last().expect("the program is always a scope")
    }

    fn enter(&mut self, scope: Key) {
        if let Some(&parent) = self.stack.last() {
            self.found.parents.insert(scope, parent);
        }
        self.stack.push(scope);
    }

    fn leave(&mut self) {
        self.stack.pop();
    }

    /// Return the symbol an identifier's value reference resolves to.
    fn symbol(&self, identifier: &IdentifierReference<'_>) -> Option<SymbolId> {
        let reference = self.scoping.get_reference(identifier.reference_id.get()?);
        if !reference.is_value() {
            return None;
        }
        reference.symbol_id()
    }

    /// Return what `expression` is as an admitted origin call, if it is one.
    ///
    /// Only `document.querySelector()`, `document.getElementById()` and
    /// `document.createElement()` on the standard `document` are origins: a
    /// local, imported or declared `document` resolves to a symbol and is not
    /// the global.
    fn origin_call(&self, expression: &Expression<'_>) -> Option<OriginCall> {
        let Expression::CallExpression(call) = transparent(expression) else {
            return None;
        };
        self.origin_of(call)
    }

    fn origin_of(&self, call: &CallExpression<'_>) -> Option<OriginCall> {
        if call.optional {
            return None;
        }
        let Expression::StaticMemberExpression(member) = &call.callee else {
            return None;
        };
        if member.optional
            || !matches!(
                member.property.name.as_str(),
                "querySelector" | "getElementById" | "createElement"
            )
        {
            return None;
        }
        let Expression::Identifier(document) = &member.object else {
            return None;
        };
        if document.name != "document" {
            return None;
        }
        let reference = self.scoping.get_reference(document.reference_id.get()?);
        if reference.symbol_id().is_some() {
            return None;
        }
        Some(match call.arguments.as_slice() {
            [Argument::SpreadElement(_)] => OriginCall::BadArgument,
            [argument] => match argument.as_expression().and_then(static_string) {
                Some(_) => OriginCall::Admitted {
                    fresh: member.property.name == "createElement",
                },
                None => OriginCall::BadArgument,
            },
            _ => OriginCall::BadArgument,
        })
    }

    /// Record a new origin made in the current scope.
    fn new_origin(&mut self, fresh: bool) -> usize {
        self.found.origins.push(Origin {
            root: self.current(),
            fresh,
        });
        self.found.origins.len() - 1
    }

    /// Return whether `expression` is a direct `intent()`, `intentNodes()`,
    /// or `noIntent()`, which the explicit forms read.
    fn is_explicit(&self, expression: &Expression<'_>) -> bool {
        matches!(
            transparent(expression),
            Expression::CallExpression(call) if self.called(call).is_some()
        )
    }

    /// Return which of `intent()`, `intentNodes()` and `noIntent()` `call`
    /// calls directly, if it does one.
    fn called(&self, call: &CallExpression<'_>) -> Option<Intrinsic> {
        if call.optional {
            return None;
        }
        let Expression::Identifier(callee) = &call.callee else {
            return None;
        };
        self.symbol(callee)
            .and_then(|symbol| self.intrinsics.get(symbol))
            .filter(|intrinsic| {
                matches!(
                    intrinsic,
                    Intrinsic::Intent | Intrinsic::IntentNodes | Intrinsic::NoIntent
                )
            })
    }

    /// Return whether `expression` is an `mf2` tagged template.
    fn is_descriptor(&self, expression: &Expression<'_>) -> bool {
        let Expression::TaggedTemplateExpression(tag) = transparent(expression) else {
            return false;
        };
        let Expression::Identifier(callee) = &tag.tag else {
            return false;
        };
        self.symbol(callee)
            .and_then(|symbol| self.intrinsics.get(symbol))
            .is_some_and(|intrinsic| intrinsic == Intrinsic::Mf2)
    }

    fn value(&self, expression: &Expression<'_>) -> Value {
        if let Some(literal) = static_literal(expression) {
            return match cook_static(self.text, literal, self.limits) {
                Some(cooked) => Value::Literal {
                    span: literal.span(),
                    cooked,
                },
                None => Value::Dynamic {
                    span: literal.span(),
                    inner: literal.span(),
                },
            };
        }
        if let Expression::ConditionalExpression(_) = transparent(expression) {
            let mut branches = Vec::new();
            return match self.branches(expression, &mut branches) {
                Ok(()) => Value::Conditional(branches),
                Err(span) => Value::Dynamic { span, inner: span },
            };
        }
        // `a || b`, `a ?? b` and `a && b` give one of their operands.
        if let Expression::LogicalExpression(_) = transparent(expression) {
            let mut branches = Vec::new();
            if self.branches(expression, &mut branches).is_ok() {
                return Value::Conditional(branches);
            }
        }
        if self.is_descriptor(expression) {
            Value::Descriptor(expression.span())
        } else {
            Value::Dynamic {
                span: expression.span(),
                inner: transparent(expression).span(),
            }
        }
    }

    /// Collect the literal branches of `expression`, one branch of a
    /// conditional value, into `branches`, but for those that show no text. A
    /// branch of another form makes the whole value dynamic; its span is
    /// returned.
    fn branches(
        &self,
        expression: &Expression<'_>,
        branches: &mut Vec<Branch>,
    ) -> Result<(), Span> {
        match transparent(expression) {
            Expression::ConditionalExpression(conditional) => {
                self.branches(&conditional.consequent, branches)?;
                self.branches(&conditional.alternate, branches)
            }
            Expression::LogicalExpression(logical) => {
                self.branches(&logical.left, branches)?;
                self.branches(&logical.right, branches)
            }
            _ if self.is_settled(expression) => Ok(()),
            other => {
                let literal = static_literal(expression).ok_or(other.span())?;
                let cooked = cook_static(self.text, literal, self.limits).ok_or(literal.span())?;
                branches.push(Branch {
                    span: literal.span(),
                    cooked,
                });
                Ok(())
            }
        }
    }

    fn receiver(&self, object: &Expression<'_>) -> Option<Receiver> {
        let object = transparent(object);
        if let Some(origin) = self.origin_call(object) {
            return Some(match origin {
                OriginCall::Admitted { .. } => Receiver::Direct {
                    root: self.current(),
                },
                OriginCall::BadArgument => Receiver::Unestablished(Unestablished::Argument),
            });
        }
        let Expression::Identifier(identifier) = object else {
            return None;
        };
        let symbol = self.symbol(identifier)?;
        Some(match *self.found.bindings.get(&symbol)? {
            Tracking::Tracked { origin, root, .. } if root == self.current() => {
                Receiver::Tracked { origin }
            }
            Tracking::Tracked { .. } => Receiver::Unestablished(Unestablished::Captured),
            Tracking::Unestablished(reason) => Receiver::Unestablished(reason),
            Tracking::AliasChain => Receiver::AliasChain,
        })
    }

    fn declare(&mut self, declarator: &VariableDeclarator<'_>) {
        let (BindingPattern::BindingIdentifier(binding), Some(init)) =
            (&declarator.id, &declarator.init)
        else {
            return;
        };
        let Some(symbol) = binding.symbol_id.get() else {
            return;
        };
        let followed = declarator.kind == VariableDeclarationKind::Const
            // A classic script's top-level bindings are shared with every
            // other script in the realm.
            && !(self.script && self.stack.len() == 1);
        let tracking = if let Some(origin) = self.origin_call(init) {
            match origin {
                OriginCall::BadArgument => Tracking::Unestablished(Unestablished::Argument),
                OriginCall::Admitted { fresh } if followed => Tracking::Tracked {
                    origin: self.new_origin(fresh),
                    root: self.current(),
                    depth: 0,
                },
                OriginCall::Admitted { .. } => Tracking::Unestablished(Unestablished::Binding),
            }
        } else if let Some(tracking) = self.aliased(init) {
            match tracking {
                Tracking::Tracked {
                    origin,
                    root,
                    depth,
                } if followed && root == self.current() => {
                    if depth + 1 > self.limits.alias_chain {
                        Tracking::AliasChain
                    } else {
                        Tracking::Tracked {
                            origin,
                            root,
                            depth: depth + 1,
                        }
                    }
                }
                Tracking::Tracked { .. } => Tracking::Unestablished(Unestablished::Binding),
                other => other,
            }
        } else {
            return;
        };
        self.found.bindings.insert(symbol, tracking);
    }

    /// Record what a `const` declarator with no known DOM origin holds, as
    /// far as the bindings known yet say.
    fn held_by(&mut self, declarator: &VariableDeclarator<'_>) {
        let (BindingPattern::BindingIdentifier(binding), Some(init)) =
            (&declarator.id, &declarator.init)
        else {
            return;
        };
        let Some(symbol) = binding.symbol_id.get() else {
            return;
        };
        if declarator.kind == VariableDeclarationKind::Const
            && !self.found.bindings.contains_key(&symbol)
        {
            self.hold(symbol, init);
        }
    }

    /// How many bindings are known to hold the document, an element, a
    /// collection of elements, or a node.
    fn held(&self) -> usize {
        self.documents.len() + self.elements.len() + self.collections.len() + self.nodes.len()
    }

    /// What the binding `init` names holds, when it is one with a known DOM
    /// origin.
    fn aliased(&self, init: &Expression<'_>) -> Option<Tracking> {
        let Expression::Identifier(aliased) = transparent(init) else {
            return None;
        };
        self.symbol(aliased)
            .and_then(|symbol| self.found.bindings.get(&symbol))
            .copied()
    }

    /// Record what the `const` binding `symbol` holds, when `init` is the
    /// document, an element found through it, a collection of elements, or
    /// a fragment or a shadow root, unless it is known already.
    fn hold(&mut self, symbol: SymbolId, init: &Expression<'_>) {
        let known = [
            &self.documents,
            &self.elements,
            &self.collections,
            &self.nodes,
        ];
        if known.iter().any(|held| held.contains(&symbol)) {
            return;
        }
        if self.is_document(init) {
            self.documents.insert(symbol);
        } else if self.element_in_dom(init) {
            self.elements.insert(symbol);
        } else if self.collection_in_dom(init) {
            self.collections.insert(symbol);
        } else if self.node_in_dom(init) {
            self.nodes.insert(symbol);
        }
    }

    fn assign(&mut self, assignment: &AssignmentExpression<'_>) {
        let AssignmentTarget::StaticMemberExpression(member) = &assignment.left else {
            return;
        };
        let name = member.property.name.as_str();
        // What is added to markup is markup of its own, and no piece of a
        // text.
        if markup_property(name) {
            self.show_markup(&assignment.right);
            return;
        }
        // The document's title, among others, shows text the profile does not
        // localize.
        let compound = assignment.operator != AssignmentOperator::Assign;
        if shown_property(name) || (name == "title" && self.is_document(&member.object)) {
            if !compound {
                self.show(&assignment.right);
            } else if !shows_no_text(&assignment.right) {
                // What is added builds the text from pieces, whatever it is.
                self.found.unfollowed.push(Unfollowed {
                    span: assignment.span,
                    inner: transparent(&assignment.right).span(),
                    shown: Shown::Compound,
                    as_markup: false,
                });
            }
            return;
        }
        let Some(sink) = sink_property(name) else {
            return;
        };
        // An attribute property is named the same on objects that are no
        // elements, such as a `dataset`, so one of a receiver with no known
        // origin is a sink only where the receiver is an element found
        // through the document.
        let element = sink.usage == TEXT_CONTENT_USAGE || self.element_in_dom(&member.object);
        self.write(
            &member.object,
            &assignment.right,
            Written {
                at: assignment.span,
                compound,
                usage: sink.usage,
                element,
            },
        );
    }

    /// Read a `setAttribute` call that names one of the attribute sinks with
    /// a static string and passes the value as its second argument. An
    /// optional call or receiver (`field.setAttribute?.(…)`,
    /// `field?.setAttribute(…)`) is outside the profile: what it sets is
    /// read where values shown outside the profile are.
    fn set_attribute(&mut self, call: &CallExpression<'_>) {
        let Expression::StaticMemberExpression(member) = &call.callee else {
            return;
        };
        if member.property.name != "setAttribute" || member.optional || call.optional {
            return;
        }
        let [name, value] = &call.arguments[..] else {
            return;
        };
        let Some(sink) = name
            .as_expression()
            .and_then(static_string)
            .and_then(sink_attribute)
        else {
            return;
        };
        let Some(value) = value.as_expression() else {
            return;
        };
        self.write(
            &member.object,
            value,
            Written {
                at: call.span,
                compound: false,
                usage: sink.usage,
                // Only an element has the method.
                element: true,
            },
        );
    }

    /// Whether `identifier` names no binding of the unit, so a global.
    fn unresolved(&self, identifier: &IdentifierReference<'_>) -> bool {
        identifier
            .reference_id
            .get()
            .is_some_and(|reference| self.scoping.get_reference(reference).symbol_id().is_none())
    }

    /// Whether `expression` is the global `name`, by its name alone or as a
    /// property of a window: the global `window`, `globalThis`, `self`,
    /// `parent` or `top`.
    fn is_global(&self, expression: &Expression<'_>, name: &str) -> bool {
        match transparent(expression) {
            Expression::Identifier(identifier) => {
                identifier.name == name && self.unresolved(identifier)
            }
            Expression::StaticMemberExpression(member) => {
                member.property.name == name
                    && matches!(
                        transparent(&member.object),
                        Expression::Identifier(holder)
                            if WINDOWS.contains(&holder.name.as_str()) && self.unresolved(holder)
                    )
            }
            _ => false,
        }
    }

    /// Whether `expression` is the binding of one of `held`.
    fn held_in(&self, expression: &Expression<'_>, held: &BTreeSet<SymbolId>) -> bool {
        matches!(
            transparent(expression),
            Expression::Identifier(identifier)
                if self.symbol(identifier).is_some_and(|symbol| held.contains(&symbol))
        )
    }

    /// Whether `expression` is the document: the global, or a `const` that
    /// holds it.
    fn is_document(&self, expression: &Expression<'_>) -> bool {
        self.is_global(expression, "document") || self.held_in(expression, &self.documents)
    }

    /// Whether `expression` is a call of one of `methods` on the document
    /// or an element found through it.
    fn queried(&self, expression: &Expression<'_>, methods: &[&str]) -> bool {
        let Expression::CallExpression(call) = transparent(expression) else {
            return false;
        };
        let Expression::StaticMemberExpression(member) = transparent(&call.callee) else {
            return false;
        };
        methods.contains(&member.property.name.as_str())
            && (self.is_document(&member.object) || self.element_in_dom(&member.object))
    }

    /// Whether `expression` is an element found through the document: a
    /// binding with a known DOM origin, a `const` that holds such an
    /// element, an element of the document such as its `body`, one an
    /// element is related to such as its `parentElement`, one a query finds,
    /// or an item of a collection of them.
    fn element_in_dom(&self, expression: &Expression<'_>) -> bool {
        match transparent(expression) {
            Expression::Identifier(identifier) => self.symbol(identifier).is_some_and(|symbol| {
                self.found.bindings.contains_key(&symbol) || self.elements.contains(&symbol)
            }),
            Expression::StaticMemberExpression(member) => {
                let name = member.property.name.as_str();
                (DOCUMENT_ELEMENTS.contains(&name) && self.is_document(&member.object))
                    || (ELEMENT_RELATIVES.contains(&name) && self.element_in_dom(&member.object))
            }
            Expression::ComputedMemberExpression(member) => self.collection_in_dom(&member.object),
            Expression::CallExpression(_) => self.queried(expression, &ELEMENT_QUERIES),
            _ => false,
        }
    }

    /// Whether `expression` is a collection of elements found through the
    /// document: a `const` that holds one, one of the document's, an
    /// element's `children`, or one a query finds.
    fn collection_in_dom(&self, expression: &Expression<'_>) -> bool {
        match transparent(expression) {
            Expression::Identifier(_) => self.held_in(expression, &self.collections),
            Expression::StaticMemberExpression(member) => {
                let name = member.property.name.as_str();
                (DOCUMENT_COLLECTIONS.contains(&name) && self.is_document(&member.object))
                    || (name == "children" && self.element_in_dom(&member.object))
            }
            Expression::CallExpression(_) => self.queried(expression, &COLLECTION_QUERIES),
            _ => false,
        }
    }

    /// Whether `expression` is a node something is inserted into: the
    /// document, an element found through it, or a fragment or a shadow
    /// root, made by the document or held in a `const`.
    fn node_in_dom(&self, expression: &Expression<'_>) -> bool {
        self.is_document(expression)
            || self.element_in_dom(expression)
            || self.held_in(expression, &self.nodes)
            || self.queried(expression, &["attachShadow", "createDocumentFragment"])
            || matches!(
                transparent(expression),
                Expression::StaticMemberExpression(member)
                    if member.property.name == "shadowRoot" && self.element_in_dom(&member.object)
            )
    }

    /// Whether `expression` is a binding an import makes, such as a
    /// library's namespace.
    fn is_import(&self, expression: &Expression<'_>) -> bool {
        matches!(
            transparent(expression),
            Expression::Identifier(identifier)
                if self.symbol(identifier).is_some_and(|symbol| {
                    self.scoping.symbol_flags(symbol).contains(SymbolFlags::Import)
                })
        )
    }

    /// Record `value` as shown through a DOM API outside the profile, unless
    /// nothing of it is left as written.
    fn show(&mut self, value: &Expression<'_>) {
        self.note_plain(value);
        if !self.is_settled(value) {
            let unfollowed = self.unfollowed(value, false);
            self.found.unfollowed.push(unfollowed);
        }
    }

    /// `value`, which is left as written where it is shown.
    fn unfollowed(&self, value: &Expression<'_>, as_markup: bool) -> Unfollowed {
        Unfollowed {
            span: value.span(),
            inner: transparent(value).span(),
            shown: if self.is_descriptor(value) {
                Shown::Descriptor
            } else {
                Shown::Text
            },
            as_markup,
        }
    }

    /// Record what is left as written of `value`, which is shown as markup.
    fn show_markup(&mut self, value: &Expression<'_>) {
        let reading = Reading {
            source: self.text,
            limits: self.limits,
            is_raw: &|tag| self.is_raw(tag),
        };
        let Some(written) = WrittenMarkup::of(value, &reading) else {
            if !self.is_settled(value) {
                let unfollowed = self.unfollowed(value, true);
                self.found.unfollowed.push(unfollowed);
            }
            return;
        };
        let is_settled = &|value: &Expression<'_>| self.is_settled_in_markup(value);
        let seen = written.seen(is_settled, &quiet_attribute);
        let values = seen.values.iter();
        // Those in an attribute nothing is known of are asked about, as
        // anywhere else.
        let asked: BTreeSet<Span> = seen.strings.iter().map(|string| string.span()).collect();
        let strings = written.strings().filter(|string| !asked.contains(string));
        let shown = ShownMarkup {
            inner: transparent(value).span(),
            strings: strings.collect(),
            values: values.map(|value| self.unfollowed(value, true)).collect(),
            texts: seen.texts,
        };
        self.found.markup.push(shown);
    }

    /// Whether `expression` is the global `String.raw`.
    fn is_raw(&self, expression: &Expression<'_>) -> bool {
        matches!(
            transparent(expression),
            Expression::StaticMemberExpression(member)
                if member.property.name == "raw" && self.is_global(&member.object, "String")
        )
    }

    /// Whether no text of `value`, which is put in markup, is left as written
    /// there: as anywhere it is shown, but that no node is shown in markup, and
    /// that a call may hand on a text it is given.
    fn is_settled_in_markup(&self, value: &Expression<'_>) -> bool {
        match transparent(value) {
            Expression::CallExpression(call) => match self.called(call) {
                Some(intrinsic) => intrinsic != Intrinsic::IntentNodes,
                None => self.is_traced(value) || self.hands_on_a_message(call),
            },
            Expression::ConditionalExpression(either) => {
                self.is_settled_in_markup(&either.consequent)
                    && self.is_settled_in_markup(&either.alternate)
            }
            // The left of `&&` is what chooses.
            Expression::LogicalExpression(either) => {
                (either.operator == LogicalOperator::And || self.is_settled_in_markup(&either.left))
                    && self.is_settled_in_markup(&either.right)
            }
            _ => self.is_settled(value),
        }
    }

    /// Whether `call` gives a text it is given, as one that escapes it does: it
    /// is given one that is settled, and nothing else that may be a text, and
    /// its value is not made from another one that it is called on.
    fn hands_on_a_message(&self, call: &CallExpression<'_>) -> bool {
        let given = || call.arguments.iter().map(Argument::as_expression);
        let made_from = match transparent(&call.callee) {
            Expression::StaticMemberExpression(member)
                if COMPOSITIONS.contains(&member.property.name.as_str()) =>
            {
                Some(&member.object)
            }
            _ => None,
        };
        given().flatten().any(|given| !shows_no_text(given))
            && given().all(|given| given.is_some_and(|given| self.is_settled_in_markup(given)))
            && made_from.is_none_or(|object| self.is_settled_in_markup(object))
    }

    /// Note each call of an intrinsic that `value`, which is shown as text,
    /// may be the value of.
    fn note_plain(&mut self, value: &Expression<'_>) {
        let mut left = vec![value];
        while let Some(value) = left.pop() {
            match transparent(value) {
                Expression::ConditionalExpression(either) => {
                    left.extend([&either.consequent, &either.alternate]);
                }
                Expression::LogicalExpression(either) => {
                    left.extend([&either.left, &either.right]);
                }
                Expression::CallExpression(call) if self.called(call).is_some() => {
                    self.found.plain.insert(key(call.span));
                }
                _ => {}
            }
        }
    }

    /// Whether no text of `value` is left as written where it is shown: it is
    /// explicit authoring, traced to it, or shows none, or it is a conditional
    /// or a logical expression each operand it may give of which is.
    ///
    /// The operands come first, here and wherever else a value is read operand
    /// by operand: what is asked of a whole value reads all of it, and would
    /// read it again for each condition it is in.
    fn is_settled(&self, value: &Expression<'_>) -> bool {
        match transparent(value) {
            Expression::ConditionalExpression(conditional) => {
                self.is_settled(&conditional.consequent) && self.is_settled(&conditional.alternate)
            }
            Expression::LogicalExpression(logical) => {
                self.is_settled(&logical.left) && self.is_settled(&logical.right)
            }
            _ => shows_no_text(value) || self.is_explicit(value) || self.is_traced(value),
        }
    }

    /// Record what `call` shows through a DOM API outside the profile: a
    /// dialog, and the answer a prompt offers, a text node, an insertion,
    /// what `document.write()` writes, an attribute a reader is told, or an
    /// attribute sink set in a way the profile does not localize: through
    /// an optional call, spelled in another case, with more arguments, or
    /// with `setAttributeNS()`. An argument of `append()` and its kin is a
    /// node or a text of its own.
    fn shown(&mut self, call: &CallExpression<'_>) {
        let argument = |index: usize| call.arguments.get(index).and_then(Argument::as_expression);
        if ["alert", "confirm"]
            .iter()
            .any(|dialog| self.is_global(&call.callee, dialog))
        {
            if let Some(message) = argument(0) {
                self.show(message);
            }
            return;
        }
        if self.is_global(&call.callee, "prompt") {
            for shown in [argument(0), argument(1)].into_iter().flatten() {
                self.show(shown);
            }
            return;
        }
        let Expression::StaticMemberExpression(member) = &call.callee else {
            return;
        };
        let name = member.property.name.as_str();
        let shown = match name {
            "createTextNode" if self.is_document(&member.object) => argument(0),
            "insertAdjacentText" => argument(1),
            "insertAdjacentHTML" => {
                if let Some(markup) = argument(1) {
                    self.show_markup(markup);
                }
                None
            }
            "setAttribute" => argument(0).and_then(static_string).and_then(|attribute| {
                let lower = attribute.to_ascii_lowercase();
                // A sink spelled as it is, by a call of two arguments that is
                // not optional, is read as a write to the sink.
                let sunk = sink_attribute(attribute).is_some()
                    && !(member.optional || call.optional)
                    && call.arguments.len() == 2;
                ((shown_attribute(&lower) || sink_attribute(&lower).is_some()) && !sunk)
                    .then(|| argument(1))
                    .flatten()
            }),
            "setAttributeNS" => argument(1)
                .and_then(static_string)
                .map(str::to_ascii_lowercase)
                .filter(|attribute| {
                    shown_attribute(attribute) || sink_attribute(attribute).is_some()
                })
                .and_then(|_| argument(2)),
            "write" | "writeln" if self.is_document(&member.object) => {
                for written in call.arguments.iter().filter_map(Argument::as_expression) {
                    self.show_markup(written);
                }
                None
            }
            // A library's function of the same name, such as an array's.
            name if INSERTIONS.contains(&name) && self.is_import(&member.object) => None,
            "append" if self.may_append_an_entry(call, &member.object) => None,
            name if INSERTIONS.contains(&name) => {
                for inserted in call.arguments.iter().filter_map(Argument::as_expression) {
                    self.note_plain(inserted);
                    if self.inserts_text(inserted) {
                        self.show(inserted);
                    }
                }
                None
            }
            _ => None,
        };
        if let Some(shown) = shown {
            self.show(shown);
        }
    }

    /// Whether `call`, an `append()` of `object`, may be the one of
    /// `FormData`, `URLSearchParams` or `Headers`, which takes a name and a
    /// value: what it is called on is no node found through the document,
    /// and it has as many arguments as theirs.
    fn may_append_an_entry(&self, call: &CallExpression<'_>, object: &Expression<'_>) -> bool {
        matches!(call.arguments.len(), 2 | 3) && !self.node_in_dom(object)
    }

    /// Whether `value`, an argument that is a node or a text, is a text left
    /// as written, as it is spelled: a literal, a template, a string another
    /// value is added to, an `mf2` tag, which is no text, or a conditional, a
    /// logical or a comma expression that may give one of these. What a name
    /// or a call gives may be a node.
    fn inserts_text(&self, value: &Expression<'_>) -> bool {
        match transparent(value) {
            Expression::ConditionalExpression(conditional) => {
                self.inserts_text(&conditional.consequent)
                    || self.inserts_text(&conditional.alternate)
            }
            Expression::LogicalExpression(logical) => {
                self.inserts_text(&logical.left) || self.inserts_text(&logical.right)
            }
            Expression::SequenceExpression(sequence) => sequence
                .expressions
                .last()
                .is_some_and(|last| self.inserts_text(last)),
            _ if self.is_settled(value) => false,
            Expression::StringLiteral(_) | Expression::TemplateLiteral(_) => true,
            Expression::BinaryExpression(_) => self.is_string(value),
            _ => self.is_descriptor(value) || self.is_raw_string(value),
        }
    }

    /// Whether `expression` is a template tagged with the global
    /// `String.raw`, which gives the template's text.
    fn is_raw_string(&self, expression: &Expression<'_>) -> bool {
        matches!(
            transparent(expression),
            Expression::TaggedTemplateExpression(tagged) if self.is_raw(&tagged.tag)
        )
    }

    /// Whether `expression` is a string as it is spelled: a literal, a
    /// template or one tagged with `String.raw`, explicit authoring, an
    /// addition of one of these, or a conditional or a logical expression
    /// that gives one whichever operand it gives, or a comma expression that
    /// ends with one.
    fn is_string(&self, expression: &Expression<'_>) -> bool {
        match transparent(expression) {
            Expression::StringLiteral(_) | Expression::TemplateLiteral(_) => true,
            Expression::BinaryExpression(binary) => {
                binary.operator == BinaryOperator::Addition
                    && (self.is_string(&binary.left) || self.is_string(&binary.right))
            }
            Expression::ConditionalExpression(conditional) => {
                self.is_string(&conditional.consequent) && self.is_string(&conditional.alternate)
            }
            Expression::LogicalExpression(logical) => {
                self.is_string(&logical.left) && self.is_string(&logical.right)
            }
            Expression::SequenceExpression(sequence) => sequence
                .expressions
                .last()
                .is_some_and(|last| self.is_string(last)),
            _ => {
                self.is_explicit(expression)
                    || self.is_traced(expression)
                    || self.is_raw_string(expression)
            }
        }
    }

    /// Whether `expression` gives a value traced to explicit authoring,
    /// which was localized, or excluded, where it was authored.
    fn is_traced(&self, expression: &Expression<'_>) -> bool {
        self.traces
            .traced(expression, self.scoping, self.intrinsics)
    }

    /// Record one write of `value` to a sink of `object`, unless the value
    /// shows no text, or is, written whole, explicit authoring, which its own
    /// recognizer reads, or a value traced to it. Text added builds the text
    /// from pieces, whatever it is.
    fn write(&mut self, object: &Expression<'_>, value: &Expression<'_>, write: Written) {
        let Written {
            at,
            compound,
            usage,
            element,
        } = write;
        self.note_plain(value);
        let is_authored = !compound && (self.is_explicit(value) || self.is_traced(value));
        if is_authored || shows_no_text(value) {
            return;
        }
        let receiver = self.receiver(object);
        if receiver.is_none() && !compound && static_literal(value).is_some() {
            self.found.outside_profile += 1;
        }
        if receiver.is_none() && !element {
            return;
        }
        self.found.candidates.push(Candidate {
            assignment: at,
            receiver: receiver.unwrap_or(Receiver::Unknown),
            written: value.span(),
            value: self.value(value),
            compound,
            usage,
        });
    }
}

/// How a value is written to a sink.
#[derive(Debug, Clone, Copy)]
struct Written {
    /// The assignment, or the `setAttribute` call.
    at: Span,
    /// Whether the assignment has an operator, such as `+=`.
    compound: bool,
    /// The usage of the text written there.
    usage: &'static str,
    /// Whether only an element can be the receiver.
    element: bool,
}

impl<'a> Visit<'a> for Surveyor<'_> {
    fn visit_program(&mut self, program: &Program<'a>) {
        self.enter(key(program.span));
        walk::walk_program(self, program);
        self.leave();
    }

    fn visit_function(&mut self, function: &Function<'a>, flags: ScopeFlags) {
        let scope = key(function.span);
        if function.is_declaration() && self.pass == Pass::Use {
            self.declarations.push((self.current(), scope));
        }
        self.enter(scope);
        walk::walk_function(self, function, flags);
        self.leave();
    }

    fn visit_arrow_function_expression(&mut self, arrow: &ArrowFunctionExpression<'a>) {
        self.enter(key(arrow.span));
        walk::walk_arrow_function_expression(self, arrow);
        self.leave();
    }

    fn visit_class(&mut self, class: &Class<'a>) {
        self.enter(key(class.span));
        walk::walk_class(self, class);
        self.leave();
    }

    fn visit_ts_module_declaration(&mut self, module: &TSModuleDeclaration<'a>) {
        self.enter(key(module.span));
        walk::walk_ts_module_declaration(self, module);
        self.leave();
    }

    fn visit_with_statement(&mut self, statement: &WithStatement<'a>) {
        if self.pass == Pass::Use {
            self.found.dynamic.insert(self.current());
        }
        walk::walk_with_statement(self, statement);
    }

    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        // A direct `eval` in sloppy code can declare bindings in the scope
        // it runs in. Modules are always strict.
        if self.script && self.pass == Pass::Use {
            if let Expression::Identifier(callee) = &call.callee {
                let unresolved = callee.reference_id.get().is_some_and(|reference| {
                    self.scoping.get_reference(reference).symbol_id().is_none()
                });
                if callee.name == "eval" && unresolved {
                    self.found.dynamic.insert(self.current());
                }
            }
        }
        if self.pass == Pass::Use {
            self.set_attribute(call);
            self.shown(call);
        }
        walk::walk_call_expression(self, call);
    }

    fn visit_new_expression(&mut self, new: &NewExpression<'a>) {
        // A text node made without the document shows its text once it is
        // inserted.
        if self.pass == Pass::Use && self.is_global(&new.callee, "Text") {
            if let Some(text) = new.arguments.first().and_then(Argument::as_expression) {
                self.show(text);
            }
        }
        walk::walk_new_expression(self, new);
    }

    fn visit_variable_declarator(&mut self, declarator: &VariableDeclarator<'a>) {
        match self.pass {
            Pass::Declare => self.declare(declarator),
            Pass::Hold => self.held_by(declarator),
            Pass::Use => {}
        }
        walk::walk_variable_declarator(self, declarator);
    }

    fn visit_for_of_statement(&mut self, statement: &ForOfStatement<'a>) {
        // Each item of a collection of elements is an element.
        if self.pass == Pass::Hold && self.collection_in_dom(&statement.right) {
            if let ForStatementLeft::VariableDeclaration(declaration) = &statement.left {
                for declarator in &declaration.declarations {
                    if let BindingPattern::BindingIdentifier(binding) = &declarator.id {
                        if let Some(symbol) = binding.symbol_id.get() {
                            self.elements.insert(symbol);
                        }
                    }
                }
            }
        }
        walk::walk_for_of_statement(self, statement);
    }

    fn visit_export_named_declaration(&mut self, export: &ExportNamedDeclaration<'a>) {
        match &export.declaration {
            Some(Declaration::VariableDeclaration(declaration)) if self.pass == Pass::Use => {
                for declarator in &declaration.declarations {
                    if let BindingPattern::BindingIdentifier(binding) = &declarator.id {
                        if let Some(symbol) = binding.symbol_id.get() {
                            self.found.exported.insert(symbol);
                        }
                    }
                }
            }
            _ => {}
        }
        walk::walk_export_named_declaration(self, export);
    }

    fn visit_assignment_expression(&mut self, assignment: &AssignmentExpression<'a>) {
        if self.pass == Pass::Use {
            self.assign(assignment);
        }
        walk::walk_assignment_expression(self, assignment);
    }

    fn visit_identifier_reference(&mut self, identifier: &IdentifierReference<'a>) {
        if self.pass != Pass::Use {
            return;
        }
        let Some(Tracking::Tracked { origin, root, .. }) = self
            .symbol(identifier)
            .and_then(|symbol| self.found.bindings.get(&symbol))
            .copied()
        else {
            return;
        };
        let Some(at) = self.stack.iter().position(|scope| *scope == root) else {
            return;
        };
        // Every scope between the one that made the receiver and this use
        // captures it.
        for scope in self.stack[at + 1..].iter().copied() {
            self.found.captures.entry(scope).or_default().insert(origin);
        }
    }
}

#[cfg(test)]
mod tests {
    use oxc_allocator::Allocator;

    use super::*;
    use crate::binding;
    use crate::grammar::Grammar;
    use crate::limits::tests::generous;
    use crate::test_support::{at, bindings, parse, reporter};

    /// Survey `text` and hand the result to `check`, with a way to find a
    /// binding's symbol by name and a scope's key by the text it starts with.
    fn surveyed(
        grammar: Grammar,
        text: &str,
        limits: &JsAuthoringLimits,
        check: impl FnOnce(&Survey, &dyn Fn(&str) -> SymbolId, &dyn Fn(&str) -> Key),
    ) {
        let allocator = Allocator::default();
        let parsed = parse(&allocator, text, grammar);
        let scoping = parsed.semantic.scoping();
        let intrinsics = binding::scan(parsed.program, &bindings(), &mut reporter(text)).unwrap();
        let survey = survey(
            parsed.program,
            text,
            grammar.is_script(),
            scoping,
            &intrinsics,
            &Traces::default(),
            limits,
        );
        let symbol = |name: &str| {
            scoping
                .symbol_ids()
                .find(|&symbol| scoping.symbol_name(symbol) == name)
                .unwrap_or_else(|| panic!("{name} is bound"))
        };
        let scope = |start: &str| {
            let (from, _) = at(text, start);
            let from = from as u32;
            *survey
                .parents
                .keys()
                .find(|(begin, _)| *begin == from)
                .unwrap_or_else(|| panic!("a scope starts at {start:?}"))
        };
        check(&survey, &symbol, &scope);
    }

    #[test]
    fn only_a_const_made_from_an_admitted_origin_or_aliasing_one_is_followed() {
        let text = "const a = document.querySelector('#a')\nconst b = a\n\
                    let c = document.createElement('c')\nconst d = document.querySelector(sel)\n\
                    const e = c\nexport function f() { const g = a }\n";
        surveyed(
            Grammar::JsModule,
            text,
            &generous(),
            |survey, symbol, scope| {
                let program = (0, text.len() as u32);
                assert!(matches!(
                    survey.bindings[&symbol("a")],
                    Tracking::Tracked { origin: 0, root, depth: 0 } if root == program
                ));
                assert!(matches!(
                    survey.bindings[&symbol("b")],
                    Tracking::Tracked {
                        origin: 0,
                        depth: 1,
                        ..
                    }
                ));
                assert!(matches!(
                    survey.bindings[&symbol("c")],
                    Tracking::Unestablished(Unestablished::Binding)
                ));
                assert!(matches!(
                    survey.bindings[&symbol("d")],
                    Tracking::Unestablished(Unestablished::Argument)
                ));
                // An alias keeps what it aliases.
                assert!(matches!(
                    survey.bindings[&symbol("e")],
                    Tracking::Unestablished(Unestablished::Binding)
                ));
                assert!(matches!(
                    survey.bindings[&symbol("g")],
                    Tracking::Unestablished(Unestablished::Binding)
                ));
                // Only a followed binding makes an origin to track.
                assert_eq!(survey.origins.len(), 1);
                let f = scope("function f()");
                assert_eq!(survey.captures[&f], BTreeSet::from([0]));
                assert_eq!(survey.parents[&f], program);
            },
        );
    }

    #[test]
    fn an_alias_past_the_bound_is_not_followed() {
        let text = "const a = document.querySelector('#a')\nconst b = a\nconst c = b\n";
        let mut limits = generous();
        limits.alias_chain = 1;
        surveyed(Grammar::JsModule, text, &limits, |survey, symbol, _| {
            assert!(matches!(
                survey.bindings[&symbol("b")],
                Tracking::Tracked { depth: 1, .. }
            ));
            assert!(matches!(
                survey.bindings[&symbol("c")],
                Tracking::AliasChain
            ));
        });
    }

    #[test]
    fn a_scripts_top_level_is_not_followed_but_its_functions_are() {
        let text = "const top = document.querySelector('#top')\n\
                    function f() { const inner = document.querySelector('#inner') }\n";
        surveyed(Grammar::JsScript, text, &generous(), |survey, symbol, _| {
            assert!(matches!(
                survey.bindings[&symbol("top")],
                Tracking::Unestablished(Unestablished::Binding)
            ));
            assert!(matches!(
                survey.bindings[&symbol("inner")],
                Tracking::Tracked { depth: 0, .. }
            ));
        });
    }

    #[test]
    fn with_and_sloppy_eval_make_a_scope_and_those_inside_it_dynamic() {
        let text = "function f(o) { with (o) { g() } function g() { h() } }\n\
                    function e(code) { eval(code) }\nfunction plain() {}\n";
        surveyed(Grammar::JsScript, text, &generous(), |survey, _, scope| {
            assert!(survey.is_dynamic(scope("function f(o)")));
            assert!(survey.is_dynamic(scope("function g()")));
            assert!(survey.is_dynamic(scope("function e(code)")));
            assert!(!survey.is_dynamic(scope("function plain()")));
        });
        // A module is strict: its `eval` declares nothing around it.
        let text = "function e(code) { eval(code) }\n";
        surveyed(Grammar::JsModule, text, &generous(), |survey, _, scope| {
            assert!(!survey.is_dynamic(scope("function e(code)")));
        });
    }

    #[test]
    fn a_function_declaration_captures_from_the_start_of_its_owner() {
        let text = "export function render() {\n  const pay = document.querySelector('#pay')\n  \
                    if (c) { function helper() { return pay } }\n  const arrow = () => pay\n}\n";
        surveyed(Grammar::JsModule, text, &generous(), |survey, _, scope| {
            let render = scope("function render()");
            assert_eq!(survey.hoisted[&render], BTreeSet::from([0]));
            // The arrow is made where it is written, so it is not hoisted.
            assert_eq!(survey.captures[&scope("() => pay")], BTreeSet::from([0]));
            assert_eq!(survey.hoisted.len(), 1);
        });
    }

    #[test]
    fn an_exported_binding_is_recorded() {
        let text = "export const pay = document.querySelector('#pay'), other = 1\nconst kept = 2\n";
        surveyed(Grammar::JsModule, text, &generous(), |survey, symbol, _| {
            assert_eq!(
                survey.exported,
                BTreeSet::from([symbol("pay"), symbol("other")])
            );
        });
    }

    #[test]
    fn each_text_content_assignment_says_what_its_receiver_and_value_are() {
        let text = "import { intent, mf2 } from 'fixture-authoring'\n\
                    const pay = document.querySelector('#pay')\n\
                    pay.textContent = 'Literal'\n\
                    pay.textContent = mf2`Tag`\n\
                    pay.textContent += label\n\
                    pay.textContent = intent('Explicit')\n\
                    document.createElement('p').textContent = `Direct`\n\
                    function later() { pay.textContent = 'Captured' }\n\
                    unknown.textContent = 'Outside'\n\
                    unknown.textContent = computed\n";
        surveyed(Grammar::JsModule, text, &generous(), |survey, _, _| {
            let summary: Vec<(&str, &str, bool)> = survey
                .candidates
                .iter()
                .map(|candidate| {
                    let receiver = match candidate.receiver {
                        Receiver::Direct { .. } => "direct",
                        Receiver::Tracked { .. } => "tracked",
                        Receiver::Unestablished(Unestablished::Captured) => "captured",
                        Receiver::Unestablished(_) => "unestablished",
                        Receiver::AliasChain => "alias-chain",
                        Receiver::Unknown => "unknown",
                    };
                    let value = match &candidate.value {
                        Value::Literal {
                            cooked: Ok(cooked), ..
                        } => match cooked.text.as_str() {
                            "Literal" => "Literal",
                            "Direct" => "Direct",
                            "Captured" => "Captured",
                            _ => "another literal",
                        },
                        Value::Literal { .. } => "unsupported",
                        Value::Conditional(_) => "conditional",
                        Value::Descriptor(_) => "descriptor",
                        Value::Dynamic { .. } => "dynamic",
                    };
                    (receiver, value, candidate.compound)
                })
                .collect();
            assert_eq!(
                summary,
                [
                    ("tracked", "Literal", false),
                    ("tracked", "descriptor", false),
                    ("tracked", "dynamic", true),
                    ("direct", "Direct", false),
                    ("captured", "Captured", false),
                    ("unknown", "another literal", false),
                    ("unknown", "dynamic", false),
                ]
            );
            // The explicit form is left to its recognizer. Both writes with
            // no known origin are candidates, since only an element has a
            // `textContent` a reader sees, and only the literal is counted.
            assert_eq!(survey.outside_profile, 1);
        });
    }
}
