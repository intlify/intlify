// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! Recognizing `intent`, `mf2` and `noIntent` in one unit.
//!
//! The recognizer walks the tree once. A call or a tagged template is an
//! authoring form only when its callee or tag is an identifier the semantic
//! pass resolved to an intrinsic binding; nothing is recognized by spelling.
//! Every other reference to an intrinsic binding is reported, because a known
//! intrinsic used in a way this profile does not read must not pass for an
//! ordinary value.
//!
//! What comes out is still host evidence: decoded message text with its input
//! map, occurrences, and parameter positions. Whether a message is well
//! formed, what it requires, and whether a use site supplies it are decided
//! afterwards by `intlify_authoring`.
//!
//! The first argument of `intent()` is classified by its syntax, seen through
//! transparent wrappers:
//!
//! | Argument | Result |
//! | --- | --- |
//! | a string, or a template without substitutions | an `intent-literal` declaration used here |
//! | an `mf2` tagged template | an `mf2-declaration` used here |
//! | a `const` binding initialized with an `mf2` tag | a use of that shared declaration |
//! | an alias of such a binding | unsupported (`declaration-alias`) |
//! | a binding imported from a unit that exports a declaration by that name | a use of that declaration |
//! | another imported binding | unsupported (`module-reference`) |
//! | a conditional each alternative of which is such a binding, or such a conditional | a use of every alternative |
//! | another conditional, or a logical expression | unsupported (`conditional-selection`) |
//! | `noIntent(...)` | unsupported (`explicit-forms-nested`) |
//! | a template with substitutions | dynamic (`template-substitution`) |
//! | anything else | dynamic (`message-dynamic`) |
//!
//! A use names a shared declaration only through the `const` binding whose
//! initializer is the tag itself, or through an import of that binding from
//! the unit that declares it, which the caller resolves and hands over.
//! Nothing is inferred about which message a value might hold at run time.
//!
//! Such a binding is read only as the message of `intent()` or
//! `intentNodes()` and in an export. Any other read of its value, such as
//! handing it to a function, writing it to an element, or renaming it, is
//! reported where it is read (`declaration-read`): a declaration gives no
//! text of its own. A read in a type position uses no value.

use std::collections::{BTreeMap, BTreeSet};

use intlify_authoring::{
    ByteRange, Exclusion, Occurrence, OccurrenceRole, ParameterBinding, ReasonFamily,
};
use oxc_ast::ast::{
    Argument, BindingPattern, CallExpression, Expression, IdentifierReference, ImportExpression,
    ModuleExportName, Program, Statement, TaggedTemplateExpression, VariableDeclarationKind,
    VariableDeclarator,
};
use oxc_ast::AstKind;
use oxc_ast_visit::{walk, Visit};
use oxc_semantic::{ReferenceId, Scoping, SymbolFlags, SymbolId};
use oxc_span::{GetSpan, Span};

use crate::binding::{self, Bindings, Intrinsic, IntrinsicSymbols};
use crate::cooked::{cook_static, cook_template, settle, Cooked};
use crate::detail;
use crate::limits::{JsAuthoringLimits, JsLimitKind};
use crate::linked::Linked;
use crate::mapping::Survey;
use crate::parameters;
use crate::parse::Parsed;
use crate::producer::annotation::Annotation;
use crate::producer::candidate::{overlapping, Declared, Recognized, Source, Target, Used};
use crate::producer::failure::ProducerFailure;
use crate::producer::report::Reporter;
use crate::span::SpanReporter;
use crate::syntax::{is_blank, static_literal, static_string, transparent};

/// How many nodes the walk enters between two cancellation probes.
///
/// Identifier references are read without being entered, so they do not
/// count toward the interval.
pub(crate) const PROBE_INTERVAL: u32 = 1024;

/// What recognizing the explicit forms of one unit gave: the candidates,
/// the unit's intrinsic bindings, where it reads a declaration as a value,
/// which is reported there already, and where each form is written, whether
/// it was established or refused.
pub(crate) struct Explicit {
    pub(crate) recognized: Recognized,
    pub(crate) intrinsics: IntrinsicSymbols,
    pub(crate) declaration_reads: BTreeSet<(u32, u32)>,
    pub(crate) forms: Vec<ByteRange>,
}

/// Recognize the explicit authoring forms of one accepted unit, whose
/// imports from other units hold what `linked` says.
pub(crate) fn recognize<C>(
    parsed: &Parsed<'_>,
    text: &str,
    bindings: &Bindings,
    linked: &Linked,
    limits: &JsAuthoringLimits,
    reporter: &mut Reporter,
    cancelled: &C,
) -> Result<Explicit, ProducerFailure>
where
    C: Fn() -> bool + ?Sized,
{
    let intrinsics = binding::scan(parsed.program, bindings, reporter)?;
    let mut recognizer = Recognizer {
        text,
        program: parsed.program,
        scoping: parsed.semantic.scoping(),
        intrinsics: &intrinsics,
        bindings,
        linked,
        limits,
        reporter,
        cancelled,
        visited: 0,
        failure: None,
        allowed: BTreeSet::new(),
        claimed: BTreeSet::new(),
        constants: BTreeMap::new(),
        tags: BTreeMap::new(),
        pending: Vec::new(),
        survey: None,
        mappings: BTreeMap::new(),
        imported_mappings: BTreeMap::new(),
        messages: Vec::new(),
        reads: Vec::new(),
        declaration_reads: BTreeSet::new(),
        forms: Vec::new(),
        found: Recognized::default(),
    };
    recognizer.visit_program(parsed.program);
    if let Some(failure) = recognizer.failure {
        return Err(failure);
    }
    recognizer.resolve()?;
    recognizer.report_shared()?;
    recognizer.report_declaration_reads()?;
    recognizer.check_overlap()?;
    Ok(Explicit {
        recognized: recognizer.found,
        declaration_reads: recognizer.declaration_reads,
        forms: recognizer.forms,
        intrinsics,
    })
}

/// What a `const` binding is initialized with, when that matters here.
#[derive(Debug, Clone, Copy)]
enum Initializer {
    /// An `mf2` tagged template, by its span.
    Mf2((u32, u32)),
    /// Another binding, which makes this one an alias.
    Alias(SymbolId),
}

/// A use of identifiers, resolved once the whole unit has been read.
///
/// An identifier may name a declaration written later in the unit, so it
/// cannot be resolved where it is met.
#[derive(Debug)]
struct Pending {
    /// Each identifier the use may name, with its span: one, or each
    /// alternative of a conditional.
    names: Vec<(Span, ReferenceId)>,
    occurrence: Occurrence,
    parameters: Option<Vec<ParameterBinding>>,
    /// The names of the mapping, for a use that assembles DOM nodes.
    elements: Option<Vec<String>>,
}

/// What an identifier handed to `intent()` turned out to name.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Named {
    /// A declaration, by index.
    Declaration(usize),
    /// A declaration another unit exports, by its occurrence there.
    Imported(Occurrence),
    /// A declaration that could not be established; it reported why.
    Failed,
    /// An intrinsic, which its own reference already reported.
    Intrinsic,
    Alias,
    Module,
    Dynamic,
}

struct Recognizer<'r, 'p, C: ?Sized> {
    text: &'r str,
    program: &'r Program<'p>,
    scoping: &'r Scoping,
    intrinsics: &'r IntrinsicSymbols,
    bindings: &'r Bindings,
    /// What the unit's imports from other units hold.
    linked: &'r Linked,
    limits: &'r JsAuthoringLimits,
    reporter: &'r mut Reporter,
    cancelled: &'r C,
    visited: u32,
    /// The first operational failure. Once set, nothing more is recognized.
    failure: Option<ProducerFailure>,
    /// References to intrinsics in a position this profile reads.
    allowed: BTreeSet<ReferenceId>,
    /// Calls and tags already read as part of an enclosing form.
    claimed: BTreeSet<(u32, u32)>,
    constants: BTreeMap<SymbolId, Initializer>,
    /// `mf2` declarations by the span of their tag.
    tags: BTreeMap<(u32, u32), usize>,
    pending: Vec<Pending>,
    /// What one walk of the unit found about its `const` bindings, made the
    /// first time a use names its mapping by an identifier.
    survey: Option<Survey>,
    /// The names of each `const` object a use took as its mapping, by the
    /// object's span, or `None` when it cannot serve as one.
    mappings: BTreeMap<(u32, u32), Option<Vec<String>>>,
    /// The names of each object of another unit a use took as its mapping,
    /// by the import that names it, or `None` when it cannot serve as one.
    imported_mappings: BTreeMap<SymbolId, Option<Vec<String>>>,
    /// Where the message argument of each `intent()` and `intentNodes()`
    /// call is written.
    messages: Vec<(u32, u32)>,
    /// Each read of the value of a `const` or an imported binding, any of
    /// which may turn out to be a declaration.
    reads: Vec<(SymbolId, Span)>,
    /// Where a declaration is read as a value, as reported.
    declaration_reads: BTreeSet<(u32, u32)>,
    /// Where each call of an intrinsic and each `mf2` tag is written.
    forms: Vec<ByteRange>,
    found: Recognized,
}

const fn key(span: Span) -> (u32, u32) {
    (span.start, span.end)
}

impl<C> Recognizer<'_, '_, C>
where
    C: Fn() -> bool + ?Sized,
{
    fn live(&self) -> bool {
        self.failure.is_none()
    }

    fn record(&mut self, result: Result<(), ProducerFailure>) {
        if let Err(failure) = result {
            self.failure.get_or_insert(failure);
        }
    }

    /// Keep where an explicit form is written.
    fn is_written(&mut self, span: Span) {
        let range = self.reporter.range(span);
        let result = range.map(|range| self.forms.push(range));
        self.record(result);
    }

    fn report(
        &mut self,
        family: ReasonFamily,
        detail: intlify_authoring::Detail,
        span: Span,
    ) -> Result<(), ProducerFailure> {
        self.reporter.at(family, detail, span)
    }

    /// Return the intrinsic an expression names directly, and the reference
    /// that names it.
    ///
    /// Only a bare identifier counts. A parenthesized, asserted, or member
    /// expression is a wrapper, and a wrapper is not read.
    fn intrinsic(&self, expression: &Expression<'_>) -> Option<(Intrinsic, ReferenceId)> {
        let Expression::Identifier(identifier) = expression else {
            return None;
        };
        let reference = identifier.reference_id.get()?;
        let symbol = self.scoping.get_reference(reference).symbol_id()?;
        Some((self.intrinsics.get(symbol)?, reference))
    }

    /// Return the intrinsic a call is a direct call of.
    fn called(&self, call: &CallExpression<'_>) -> Option<(Intrinsic, ReferenceId)> {
        if call.optional {
            return None;
        }
        self.intrinsic(&call.callee)
    }

    fn claim(&mut self, span: Span, reference: ReferenceId) {
        self.claimed.insert(key(span));
        self.allowed.insert(reference);
    }

    fn declare(
        &mut self,
        span: Span,
        role: OccurrenceRole,
        cooked: Cooked,
        parameters: Option<Vec<ParameterBinding>>,
    ) -> Result<usize, ProducerFailure> {
        if self.found.declarations.len() as u64 >= self.limits.authoring.declarations {
            return Err(ProducerFailure::Authoring(
                intlify_authoring::AuthoringFailure::Limit(
                    intlify_authoring::AuthoringLimitKind::Declarations,
                ),
            ));
        }
        let occurrence = self.reporter.occurrence(span, role)?;
        self.found.declarations.push(Declared {
            occurrence,
            source: Source::Authored,
            text: cooked.text,
            input_map: cooked.input_map,
            parameters,
            annotation: Annotation::Absent,
        });
        Ok(self.found.declarations.len() - 1)
    }

    fn use_declaration(
        &mut self,
        occurrence: Occurrence,
        declarations: Vec<Target>,
        shared: bool,
        parameters: Vec<ParameterBinding>,
        elements: Option<Vec<String>>,
    ) -> Result<(), ProducerFailure> {
        if self.found.uses.len() as u64 >= self.limits.references {
            return Err(ProducerFailure::Limit(JsLimitKind::References));
        }
        self.found.uses.push(Used {
            occurrence,
            declarations,
            shared,
            parameters,
            elements,
        });
        Ok(())
    }

    /// Declare one `mf2` tagged template.
    fn mf2(
        &mut self,
        tag: &TaggedTemplateExpression<'_>,
        parameters: Option<Vec<ParameterBinding>>,
    ) -> Result<Option<usize>, ProducerFailure> {
        // An authoring tag holds no substitutions: runtime values belong in
        // MF2 variables and the parameter object.
        if !tag.quasi.expressions.is_empty() {
            self.report(
                ReasonFamily::AuthoringSourceDynamic,
                detail::template_substitution(),
                tag.span,
            )?;
            return Ok(None);
        }
        let Some(element) = tag.quasi.quasis.first() else {
            return Ok(None);
        };
        let Some(cooked) = settle(
            cook_template(self.text, element, self.limits),
            tag.span,
            self.reporter,
        )?
        else {
            return Ok(None);
        };
        let index = self.declare(tag.span, OccurrenceRole::Mf2Declaration, cooked, parameters)?;
        self.tags.insert(key(tag.span), index);
        Ok(Some(index))
    }

    /// Read one direct `intent()` call, or, when it `assembles`, one
    /// `intentNodes()` call, whose second argument is the mapping from
    /// markup names to the functions that create their elements. The
    /// message takes the same forms in both.
    fn intent(
        &mut self,
        call: &CallExpression<'_>,
        assembles: bool,
    ) -> Result<(), ProducerFailure> {
        let unsupported = ReasonFamily::AuthoringFormUnsupported;
        // Whatever form the message takes, a read inside it is a read as
        // the message, which the form itself is reported for.
        if let Some(message) = call.arguments.first() {
            self.messages.push(key(message.span()));
        }
        let arguments = if assembles {
            detail::intent_nodes_arguments
        } else {
            detail::intent_arguments
        };
        if let Some(spread) = call.arguments.iter().find(|argument| argument.is_spread()) {
            return self.report(unsupported, arguments(), spread.span());
        }
        let (source, mapping, parameters) = match (assembles, call.arguments.as_slice()) {
            (false, [source]) => (source, None, None),
            (false, [source, parameters]) => (source, None, Some(parameters)),
            (true, [source, mapping]) => (source, Some(mapping), None),
            (true, [source, mapping, parameters]) => (source, Some(mapping), Some(parameters)),
            // There is no further argument: metadata is not an argument.
            (false, [_, _, extra, ..]) | (true, [_, _, _, extra, ..]) => {
                return self.report(unsupported, arguments(), extra.span())
            }
            _ => return self.report(unsupported, arguments(), call.span),
        };
        let Some(source) = source.as_expression() else {
            return Ok(());
        };
        let mut supplied = match parameters {
            None => Some(Vec::new()),
            Some(argument) => parameters::read(
                argument,
                self.text,
                self.limits,
                self.reporter,
                &parameters::PARAMETERS,
            )?,
        };
        // A mapping that cannot be read establishes no use, as a parameter
        // object that cannot be read does not.
        let elements = match mapping {
            None => None,
            Some(argument) => {
                let names = self.mapping(argument)?;
                if names.is_none() {
                    supplied = None;
                }
                Some(names.unwrap_or_default())
            }
        };
        let occurrence = self
            .reporter
            .occurrence(call.span, OccurrenceRole::Reference)?;

        if let Some(literal) = static_literal(source) {
            let Some(cooked) = cook_static(self.text, literal, self.limits) else {
                return Ok(());
            };
            let cooked = settle(cooked, literal.span(), self.reporter)?;
            return self.inline(literal.span(), cooked, occurrence, supplied, elements);
        }
        match transparent(source) {
            Expression::TemplateLiteral(_) => self.report(
                ReasonFamily::AuthoringSourceDynamic,
                detail::template_substitution(),
                source.span(),
            ),
            Expression::TaggedTemplateExpression(tag) => match self.intrinsic(&tag.tag) {
                Some((Intrinsic::Mf2, reference)) => {
                    self.claim(tag.span, reference);
                    let Some(index) = self.mf2(tag, supplied.clone())? else {
                        return Ok(());
                    };
                    match supplied {
                        Some(parameters) => self.use_declaration(
                            occurrence,
                            vec![Target::Local(index)],
                            false,
                            parameters,
                            elements,
                        ),
                        None => Ok(()),
                    }
                }
                _ => self.report(
                    ReasonFamily::AuthoringSourceDynamic,
                    detail::message_dynamic(),
                    source.span(),
                ),
            },
            Expression::Identifier(identifier) => {
                if let Some(reference) = identifier.reference_id.get() {
                    self.pending.push(Pending {
                        names: vec![(identifier.span, reference)],
                        occurrence,
                        parameters: supplied,
                        elements,
                    });
                }
                Ok(())
            }
            Expression::ConditionalExpression(_) => {
                let mut names = Vec::new();
                match alternatives(source, &mut names) {
                    Ok(()) => {
                        // Only the alternatives are read as the message: a
                        // condition reads its value.
                        let whole = key(source.span());
                        if let Some(at) = self.messages.iter().rposition(|read| *read == whole) {
                            self.messages.remove(at);
                        }
                        self.messages
                            .extend(names.iter().map(|(span, _)| key(*span)));
                        self.pending.push(Pending {
                            names,
                            occurrence,
                            parameters: supplied,
                            elements,
                        });
                        Ok(())
                    }
                    Err(span) => self.report(unsupported, detail::conditional_selection(), span),
                }
            }
            Expression::LogicalExpression(_) => {
                self.report(unsupported, detail::conditional_selection(), source.span())
            }
            Expression::CallExpression(inner) => match self.called(inner) {
                Some((Intrinsic::NoIntent, reference)) => {
                    self.claim(inner.span, reference);
                    self.report(unsupported, detail::explicit_forms_nested(), call.span)
                }
                _ => self.report(
                    ReasonFamily::AuthoringSourceDynamic,
                    detail::message_dynamic(),
                    source.span(),
                ),
            },
            _ => self.report(
                ReasonFamily::AuthoringSourceDynamic,
                detail::message_dynamic(),
                source.span(),
            ),
        }
    }

    /// Read the mapping of one `intentNodes()` call: an object literal
    /// written at the call, or one a `const` declaration of the unit holds,
    /// or one another unit exports that an import of the unit names,
    /// directly or through `const` declarations that only rename it.
    ///
    /// An object is read once, whichever uses name it, and a write of one of
    /// its properties anywhere in the unit is reported at the member
    /// written; the object then serves no use. Another unit's object is read
    /// as that unit reads it, and reported there when it cannot be read.
    fn mapping(&mut self, argument: &Argument<'_>) -> Result<Option<Vec<String>>, ProducerFailure> {
        let symbol = match argument.as_expression().map(transparent) {
            Some(Expression::Identifier(identifier)) => identifier
                .reference_id
                .get()
                .and_then(|reference| self.scoping.get_reference(reference).symbol_id()),
            _ => None,
        };
        if let Some(symbol) = symbol {
            self.ensure_survey()?;
            let survey = self.survey.as_ref().expect("the survey is made");
            if let Some(mapping) = survey.mapping(symbol) {
                let object = key(mapping.span);
                if let Some(names) = self.mappings.get(&object) {
                    return Ok(names.clone());
                }
                let (reading, writes) = (mapping.reading.clone(), mapping.writes.to_vec());
                for record in reading.records {
                    self.reporter.push(record)?;
                }
                self.report_writes(&writes)?;
                let names = reading.names.filter(|_| writes.is_empty());
                self.mappings.insert(object, names.clone());
                return Ok(names);
            }
            if let Some(import) = survey.import(symbol) {
                if let Some(names) = self.imported_mappings.get(&import) {
                    return Ok(names.clone());
                }
                let writes = survey.writes(import).to_vec();
                // An object that cannot be read as a mapping is reported
                // where it is written, by the unit that declares it.
                let names = self.linked.mappings[self.scoping.symbol_name(import)]
                    .names
                    .clone()
                    .filter(|_| writes.is_empty());
                self.report_writes(&writes)?;
                self.imported_mappings.insert(import, names.clone());
                return Ok(names);
            }
        }
        let read = parameters::read(
            argument,
            self.text,
            self.limits,
            self.reporter,
            &parameters::ELEMENTS,
        )?;
        Ok(read.map(|bindings| {
            bindings
                .iter()
                .map(|binding| binding.name().to_owned())
                .collect()
        }))
    }

    /// Make the walk of the unit that finds its `const` objects and the
    /// members it writes, the first time it is needed.
    fn ensure_survey(&mut self) -> Result<(), ProducerFailure> {
        if self.survey.is_none() {
            let root = self.scoping.root_scope_id();
            let imports = self
                .scoping
                .iter_bindings_in(root)
                .filter(|symbol| {
                    self.scoping
                        .symbol_flags(*symbol)
                        .contains(SymbolFlags::Import)
                        && self
                            .linked
                            .mappings
                            .contains_key(self.scoping.symbol_name(*symbol))
                })
                .collect();
            self.survey = Some(Survey::of(
                self.program,
                self.scoping,
                self.text,
                self.limits,
                self.reporter.source(),
                &imports,
                self.cancelled,
            )?);
        }
        Ok(())
    }

    /// Report each member of `writes`, written in an object a use takes as
    /// its mapping.
    fn report_writes(&mut self, writes: &[Span]) -> Result<(), ProducerFailure> {
        for member in writes {
            self.report(
                ReasonFamily::AuthoringFormUnsupported,
                detail::elements_written(),
                *member,
            )?;
        }
        Ok(())
    }

    /// Report what no use of the unit reported about an object a use of
    /// another unit takes as its mapping: for each such object of the unit,
    /// what reading it gave and the members the unit writes, and for each
    /// such object it imports, the members it writes through the import.
    fn report_shared(&mut self) -> Result<(), ProducerFailure> {
        let imported_used = self.linked.mappings.values().any(|mapping| mapping.used);
        if self.linked.used_objects.is_empty() && !imported_used {
            return Ok(());
        }
        self.ensure_survey()?;
        let survey = self.survey.as_ref().expect("the survey is made");
        let mut own = Vec::new();
        for mapping in survey.objects() {
            let object = key(mapping.span);
            if self.linked.used_objects.contains(&object) && !self.mappings.contains_key(&object) {
                own.push((object, mapping.reading.clone(), mapping.writes.to_vec()));
            }
        }
        let mut imported = Vec::new();
        for import in survey.imports() {
            let used = self.linked.mappings[self.scoping.symbol_name(*import)].used;
            if used && !self.imported_mappings.contains_key(import) {
                imported.push((*import, survey.writes(*import).to_vec()));
            }
        }
        for (object, reading, writes) in own {
            for record in reading.records {
                self.reporter.push(record)?;
            }
            self.report_writes(&writes)?;
            self.mappings.insert(object, None);
        }
        for (import, writes) in imported {
            self.report_writes(&writes)?;
            self.imported_mappings.insert(import, None);
        }
        Ok(())
    }

    /// Declare a literal `intent()` source and its use at the call.
    fn inline(
        &mut self,
        span: Span,
        cooked: Option<Cooked>,
        occurrence: Occurrence,
        supplied: Option<Vec<ParameterBinding>>,
        elements: Option<Vec<String>>,
    ) -> Result<(), ProducerFailure> {
        let Some(cooked) = cooked else {
            return Ok(());
        };
        let index = self.declare(
            span,
            OccurrenceRole::IntentLiteral,
            cooked,
            supplied.clone(),
        )?;
        match supplied {
            Some(parameters) => self.use_declaration(
                occurrence,
                vec![Target::Local(index)],
                false,
                parameters,
                elements,
            ),
            None => Ok(()),
        }
    }

    /// Read one direct `noIntent()` call.
    fn exclusion(&mut self, call: &CallExpression<'_>) -> Result<(), ProducerFailure> {
        let unsupported = ReasonFamily::AuthoringFormUnsupported;
        if let Some(spread) = call.arguments.iter().find(|argument| argument.is_spread()) {
            return self.report(unsupported, detail::exclusion_arguments(), spread.span());
        }
        let (value, reason) = match call.arguments.as_slice() {
            [] | [_] => {
                return self.report(unsupported, detail::exclusion_reason_missing(), call.span)
            }
            [value, reason] => (value, reason),
            [_, _, extra, ..] => {
                return self.report(unsupported, detail::exclusion_arguments(), extra.span())
            }
        };
        let (Some(value), Some(reason)) = (value.as_expression(), reason.as_expression()) else {
            return Ok(());
        };

        // A value that is itself explicitly localized cannot also be excluded.
        // The order the two are written in does not decide between them.
        match transparent(value) {
            Expression::CallExpression(inner) => {
                if let Some((Intrinsic::Intent | Intrinsic::IntentNodes, reference)) =
                    self.called(inner)
                {
                    self.claim(inner.span, reference);
                    return self.report(unsupported, detail::explicit_forms_nested(), call.span);
                }
            }
            Expression::TaggedTemplateExpression(tag) => {
                if let Some((Intrinsic::Mf2, reference)) = self.intrinsic(&tag.tag) {
                    self.claim(tag.span, reference);
                    return self.report(unsupported, detail::explicit_forms_nested(), call.span);
                }
            }
            _ => {}
        }

        let Some(literal) = static_literal(reason) else {
            return self.report(
                unsupported,
                detail::exclusion_reason_dynamic(),
                reason.span(),
            );
        };
        let Some(cooked) = cook_static(self.text, literal, self.limits) else {
            return Ok(());
        };
        let Some(cooked) = settle(cooked, literal.span(), self.reporter)? else {
            return Ok(());
        };
        if is_blank(&cooked.text) {
            return self.report(unsupported, detail::exclusion_reason_empty(), reason.span());
        }
        if self.found.exclusions.len() as u64 >= self.limits.exclusions {
            return Err(ProducerFailure::Limit(JsLimitKind::Exclusions));
        }
        let occurrence = self
            .reporter
            .occurrence(call.span, OccurrenceRole::Exclusion)?;
        let exclusion = Exclusion::new(occurrence, &cooked.text).map_err(|_| {
            ProducerFailure::ParserInvariant {
                unit: self.reporter.source().unit().clone(),
            }
        })?;
        self.found.exclusions.push(exclusion);
        Ok(())
    }

    /// Resolve every identifier handed to `intent()`.
    fn resolve(&mut self) -> Result<(), ProducerFailure> {
        for pending in std::mem::take(&mut self.pending) {
            // Every name has to be a declaration for the use to stand; each
            // one that is not is reported.
            let mut declarations = Vec::with_capacity(pending.names.len());
            let mut settled = true;
            for (span, reference) in pending.names {
                let symbol = self.scoping.get_reference(reference).symbol_id();
                let target = match self.named(symbol) {
                    Named::Declaration(index) => Target::Local(index),
                    Named::Imported(occurrence) => Target::Imported(occurrence),
                    Named::Failed | Named::Intrinsic => {
                        settled = false;
                        continue;
                    }
                    Named::Alias => {
                        settled = false;
                        self.report(
                            ReasonFamily::AuthoringFormUnsupported,
                            detail::declaration_alias(),
                            span,
                        )?;
                        continue;
                    }
                    Named::Module => {
                        settled = false;
                        self.report(
                            ReasonFamily::AuthoringFormUnsupported,
                            detail::module_reference(),
                            span,
                        )?;
                        continue;
                    }
                    Named::Dynamic => {
                        settled = false;
                        self.report(
                            ReasonFamily::AuthoringSourceDynamic,
                            detail::message_dynamic(),
                            span,
                        )?;
                        continue;
                    }
                };
                if !declarations.contains(&target) {
                    declarations.push(target);
                }
            }
            if let (true, Some(parameters)) = (settled, pending.parameters) {
                self.use_declaration(
                    pending.occurrence,
                    declarations,
                    true,
                    parameters,
                    pending.elements,
                )?;
            }
        }
        Ok(())
    }

    /// Return what one identifier's binding names.
    fn named(&self, symbol: Option<SymbolId>) -> Named {
        // An unresolved identifier is a global, whose value is not known here.
        let Some(mut symbol) = symbol else {
            return Named::Dynamic;
        };
        let mut aliased = false;
        // Each step follows one `const` alias, and an alias chain cannot be
        // longer than the number of constants, even written as a cycle.
        for _ in 0..=self.constants.len() {
            match self.constants.get(&symbol) {
                Some(Initializer::Mf2(span)) => {
                    return match (aliased, self.tags.get(span)) {
                        (true, _) => Named::Alias,
                        (false, Some(&index)) => Named::Declaration(index),
                        (false, None) => Named::Failed,
                    };
                }
                Some(Initializer::Alias(target)) => {
                    aliased = true;
                    symbol = *target;
                }
                None => break,
            }
        }
        if self.intrinsics.get(symbol).is_some() {
            Named::Intrinsic
        } else if self
            .scoping
            .symbol_flags(symbol)
            .contains(SymbolFlags::Import)
        {
            match self
                .linked
                .declarations
                .get(self.scoping.symbol_name(symbol))
            {
                Some(_) if aliased => Named::Alias,
                Some(occurrence) => Named::Imported(occurrence.clone()),
                None => Named::Module,
            }
        } else {
            Named::Dynamic
        }
    }

    /// Report each read of a declaration's value that is neither inside the
    /// message of a use nor an export of the binding.
    fn report_declaration_reads(&mut self) -> Result<(), ProducerFailure> {
        let exported = exported_names(self.program);
        for (symbol, span) in std::mem::take(&mut self.reads) {
            let declared = matches!(self.constants.get(&symbol), Some(Initializer::Mf2(_)));
            let imported = self
                .scoping
                .symbol_flags(symbol)
                .contains(SymbolFlags::Import)
                && self
                    .linked
                    .declarations
                    .contains_key(self.scoping.symbol_name(symbol));
            if !(declared || imported) {
                continue;
            }
            let read = key(span);
            let allowed = exported.contains(&read)
                || self
                    .messages
                    .iter()
                    .any(|message| message.0 <= read.0 && read.1 <= message.1);
            if !allowed {
                self.report(
                    ReasonFamily::AuthoringFormUnsupported,
                    detail::declaration_read(),
                    span,
                )?;
                self.declaration_reads.insert(read);
            }
        }
        Ok(())
    }

    /// Check that no two declarations claim overlapping source.
    fn check_overlap(&self) -> Result<(), ProducerFailure> {
        if overlapping(&self.found.declarations) {
            return Err(ProducerFailure::DeclarationOverlap {
                unit: self.reporter.source().unit().clone(),
            });
        }
        Ok(())
    }
}

impl<'a, C> Visit<'a> for Recognizer<'_, '_, C>
where
    C: Fn() -> bool + ?Sized,
{
    fn enter_node(&mut self, _kind: AstKind<'a>) {
        self.visited = self.visited.wrapping_add(1);
        if self.visited.is_multiple_of(PROBE_INTERVAL) && self.live() && (self.cancelled)() {
            self.failure = Some(ProducerFailure::Cancelled);
        }
    }

    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        if !self.live() {
            return;
        }
        match self.called(call) {
            Some((
                intrinsic @ (Intrinsic::Intent | Intrinsic::IntentNodes | Intrinsic::NoIntent),
                reference,
            )) => {
                self.allowed.insert(reference);
                self.is_written(call.span);
                if !self.claimed.contains(&key(call.span)) {
                    let result = match intrinsic {
                        Intrinsic::Intent => self.intent(call, false),
                        Intrinsic::IntentNodes => self.intent(call, true),
                        _ => self.exclusion(call),
                    };
                    self.record(result);
                }
            }
            // `mf2` is a tag, not a function; calling it is reported where it
            // is referenced.
            Some((Intrinsic::Mf2, _)) | None => {}
        }
        walk::walk_call_expression(self, call);
    }

    fn visit_tagged_template_expression(&mut self, tag: &TaggedTemplateExpression<'a>) {
        if !self.live() {
            return;
        }
        if let Some((Intrinsic::Mf2, reference)) = self.intrinsic(&tag.tag) {
            self.allowed.insert(reference);
            self.is_written(tag.span);
            if !self.claimed.contains(&key(tag.span)) {
                // A tag not used where it is written is still a declaration;
                // it keeps its identity until a later change retires it.
                let result = self.mf2(tag, None).map(|_| ());
                self.record(result);
            }
        }
        walk::walk_tagged_template_expression(self, tag);
    }

    fn visit_variable_declarator(&mut self, declarator: &VariableDeclarator<'a>) {
        if !self.live() {
            return;
        }
        if declarator.kind == VariableDeclarationKind::Const {
            if let (BindingPattern::BindingIdentifier(binding), Some(init)) =
                (&declarator.id, &declarator.init)
            {
                if let Some(symbol) = binding.symbol_id.get() {
                    let initializer = match transparent(init) {
                        Expression::TaggedTemplateExpression(tag)
                            if matches!(self.intrinsic(&tag.tag), Some((Intrinsic::Mf2, _))) =>
                        {
                            Some(Initializer::Mf2(key(tag.span)))
                        }
                        Expression::Identifier(identifier) => identifier
                            .reference_id
                            .get()
                            .and_then(|reference| self.scoping.get_reference(reference).symbol_id())
                            .map(Initializer::Alias),
                        _ => None,
                    };
                    if let Some(initializer) = initializer {
                        self.constants.insert(symbol, initializer);
                    }
                }
            }
        }
        walk::walk_variable_declarator(self, declarator);
    }

    fn visit_identifier_reference(&mut self, identifier: &IdentifierReference<'a>) {
        if !self.live() {
            return;
        }
        let Some(reference) = identifier.reference_id.get() else {
            return;
        };
        let resolved = self.scoping.get_reference(reference);
        // A type position names the binding without using its value.
        if !resolved.is_value() || self.allowed.contains(&reference) {
            return;
        }
        if let Some(symbol) = resolved.symbol_id() {
            if self
                .scoping
                .symbol_flags(symbol)
                .intersects(SymbolFlags::ConstVariable | SymbolFlags::Import)
            {
                self.reads.push((symbol, identifier.span));
            }
        }
        if resolved
            .symbol_id()
            .is_some_and(|symbol| self.intrinsics.get(symbol).is_some())
        {
            let result = self.report(
                ReasonFamily::AuthoringFormUnsupported,
                detail::intrinsic_use_unsupported(),
                identifier.span,
            );
            self.record(result);
        }
    }

    fn visit_import_expression(&mut self, import: &ImportExpression<'a>) {
        if !self.live() {
            return;
        }
        if static_string(&import.source).is_some_and(|module| self.bindings.registers(module)) {
            let result = self.report(
                ReasonFamily::AuthoringFormUnsupported,
                detail::import_form_unsupported(),
                import.span,
            );
            self.record(result);
        }
        walk::walk_import_expression(self, import);
    }
}

/// Where `program` names a binding it exports: in an `export { … }` list
/// without a source, or as `export default`.
fn exported_names(program: &Program<'_>) -> BTreeSet<(u32, u32)> {
    let mut names = BTreeSet::new();
    for statement in &program.body {
        match statement {
            Statement::ExportNamedDeclaration(export) if export.source.is_none() => {
                for specifier in &export.specifiers {
                    if let ModuleExportName::IdentifierReference(local) = &specifier.local {
                        names.insert(key(local.span));
                    }
                }
            }
            Statement::ExportDefaultDeclaration(export) => {
                if let Some(Expression::Identifier(local)) =
                    export.declaration.as_expression().map(transparent)
                {
                    names.insert(key(local.span));
                }
            }
            _ => {}
        }
    }
    names
}

/// Collect the identifiers a conditional `intent()` source chooses among
/// into `names`, through nested conditionals. An alternative of another
/// form makes the conditional unsupported; its span is returned.
fn alternatives(
    expression: &Expression<'_>,
    names: &mut Vec<(Span, ReferenceId)>,
) -> Result<(), Span> {
    match transparent(expression) {
        Expression::ConditionalExpression(conditional) => {
            alternatives(&conditional.consequent, names)?;
            alternatives(&conditional.alternate, names)
        }
        Expression::Identifier(identifier) => match identifier.reference_id.get() {
            Some(reference) => {
                names.push((identifier.span, reference));
                Ok(())
            }
            None => Err(identifier.span),
        },
        other => Err(other.span()),
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::fmt::Write;

    use intlify_authoring::{AuthoringFailure, AuthoringLimitKind, Location};
    use oxc_allocator::Allocator;

    use super::*;
    use crate::grammar::Grammar;
    use crate::limits::tests::generous;
    use crate::test_support::{at, bindings, nth, parse, reporter, PRELUDE};

    type Range = (u64, u64);

    /// Each record a unit made, as its detail and range.
    type Records = Vec<(&'static str, Range)>;

    /// Everything one unit's recognition handed over, reduced to what a
    /// fixture asserts: each declaration's role, range, decoded text and the
    /// names its own use site supplied; each use's range, the declaration it
    /// uses, whether that is shared, and the names it supplied; each
    /// exclusion's range and reason; and each record's detail and range.
    #[derive(Debug, PartialEq)]
    struct Seen {
        declarations: Vec<(OccurrenceRole, Range, String, Option<Vec<String>>)>,
        uses: Vec<(Range, Vec<usize>, bool, Vec<String>)>,
        exclusions: Vec<(Range, String)>,
        records: Records,
    }

    fn range(occurrence: &Occurrence) -> Range {
        let range = occurrence.range();
        (range.start(), range.end())
    }

    fn names(parameters: &[ParameterBinding]) -> Vec<String> {
        parameters
            .iter()
            .map(|binding| binding.name().to_owned())
            .collect()
    }

    /// Recognize the explicit forms in `text`, returning what was handed
    /// over as it is and the records the unit made.
    fn run<C>(
        grammar: Grammar,
        text: &str,
        limits: &JsAuthoringLimits,
        cancelled: &C,
    ) -> Result<(Recognized, Records), ProducerFailure>
    where
        C: Fn() -> bool + ?Sized,
    {
        let arena = Allocator::default();
        let parsed = parse(&arena, text, grammar);
        let mut reporter = reporter(text);
        let Explicit { recognized, .. } = recognize(
            &parsed,
            text,
            &bindings(),
            &Linked::default(),
            limits,
            &mut reporter,
            cancelled,
        )?;
        let records = reporter
            .into_diagnostics()
            .iter()
            .map(|record| {
                let Location::Region(region) = record.location() else {
                    panic!("a host record points into the unit");
                };
                (
                    record.detail().expect("a detail").as_str(),
                    (region.range().start(), region.range().end()),
                )
            })
            .collect();
        Ok((recognized, records))
    }

    fn seen_as(grammar: Grammar, text: &str) -> Seen {
        let (recognized, records) =
            run(grammar, text, &generous(), &|| false).expect("recognition runs");
        Seen {
            declarations: recognized
                .declarations
                .iter()
                .map(|declared| {
                    (
                        declared.occurrence.role(),
                        range(&declared.occurrence),
                        declared.text.clone(),
                        declared.parameters.as_deref().map(names),
                    )
                })
                .collect(),
            uses: recognized
                .uses
                .iter()
                .map(|used| {
                    assert_eq!(used.occurrence.role(), OccurrenceRole::Reference);
                    (
                        range(&used.occurrence),
                        used.declarations
                            .iter()
                            .map(|target| match target {
                                Target::Local(index) => *index,
                                Target::Imported(_) => panic!("a unit alone imports nothing"),
                            })
                            .collect(),
                        used.shared,
                        names(&used.parameters),
                    )
                })
                .collect(),
            exclusions: recognized
                .exclusions
                .iter()
                .map(|exclusion| {
                    assert_eq!(exclusion.occurrence().role(), OccurrenceRole::Exclusion);
                    (range(exclusion.occurrence()), exclusion.reason().to_owned())
                })
                .collect(),
            records,
        }
    }

    fn seen(body: &str) -> (String, Seen) {
        let text = format!("{PRELUDE}{body}");
        let seen = seen_as(Grammar::JsModule, &text);
        (text, seen)
    }

    fn strings(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_owned()).collect()
    }

    #[test]
    fn a_literal_source_is_decoded_and_used_where_it_is_written() {
        let (text, seen) = seen("intent('Pay\\x20now')\n");
        assert_eq!(
            seen,
            Seen {
                declarations: vec![(
                    OccurrenceRole::IntentLiteral,
                    at(&text, "'Pay\\x20now'"),
                    "Pay now".to_owned(),
                    Some(vec![]),
                )],
                uses: vec![(at(&text, "intent('Pay\\x20now')"), vec![0], false, vec![])],
                exclusions: vec![],
                records: vec![],
            }
        );
        // The input map leads each run of decoded text back to its source:
        // the text either side of the escape by position, and the escape as
        // a whole.
        let (recognized, _) = run(Grammar::JsModule, &text, &generous(), &|| false).unwrap();
        let map: Vec<(Range, Range)> = recognized.declarations[0]
            .input_map
            .iter()
            .map(|segment| {
                let (input, source) = (segment.input(), segment.source());
                ((input.start(), input.end()), (source.start(), source.end()))
            })
            .collect();
        assert_eq!(
            map,
            [
                ((0, 3), at(&text, "Pay")),
                ((3, 4), at(&text, "\\x20")),
                ((4, 7), at(&text, "now")),
            ]
        );
    }

    #[test]
    fn a_nested_tag_is_declared_once_with_its_use_sites_parameters() {
        let (text, seen) = seen("render(intent(mf2`Hello {$name}!`, { name }))\n");
        let tag = at(&text, "mf2`Hello {$name}!`");
        assert_eq!(
            seen,
            Seen {
                declarations: vec![(
                    OccurrenceRole::Mf2Declaration,
                    tag,
                    "Hello {$name}!".to_owned(),
                    Some(strings(&["name"])),
                )],
                uses: vec![(
                    at(&text, "intent(mf2`Hello {$name}!`, { name })"),
                    vec![0],
                    false,
                    strings(&["name"])
                )],
                exclusions: vec![],
                // The tag's reference was read as part of the call, so it is
                // not reported as a use of `mf2` somewhere else.
                records: vec![],
            }
        );
    }

    #[test]
    fn a_shared_declaration_is_resolved_wherever_it_is_written() {
        let (text, seen) = seen(
            "export function render(name) {\n  return intent(later, { name })\n}\n\
             const later = mf2`Hello {$name}!`\nintent(later)\n",
        );
        assert_eq!(
            seen,
            Seen {
                // A shared declaration has no use site of its own; each use
                // is compared on its own.
                declarations: vec![(
                    OccurrenceRole::Mf2Declaration,
                    at(&text, "mf2`Hello {$name}!`"),
                    "Hello {$name}!".to_owned(),
                    None,
                )],
                uses: vec![
                    (
                        at(&text, "intent(later, { name })"),
                        vec![0],
                        true,
                        strings(&["name"])
                    ),
                    (at(&text, "intent(later)"), vec![0], true, vec![]),
                ],
                exclusions: vec![],
                records: vec![],
            }
        );
    }

    #[test]
    fn a_tag_nothing_uses_is_still_a_declaration() {
        let (text, seen) = seen("export const unused = mf2`Not shown yet`\n");
        assert_eq!(
            seen.declarations,
            [(
                OccurrenceRole::Mf2Declaration,
                at(&text, "mf2`Not shown yet`"),
                "Not shown yet".to_owned(),
                None,
            )]
        );
        assert_eq!(seen.uses, []);
    }

    #[test]
    fn an_unreadable_parameter_object_keeps_the_declaration_without_a_use() {
        let (text, seen) =
            seen("intent('Pay now', params)\nconst greeting = mf2`Hi`\nintent(greeting, params)\n");
        assert_eq!(
            seen,
            Seen {
                declarations: vec![
                    (
                        OccurrenceRole::IntentLiteral,
                        at(&text, "'Pay now'"),
                        "Pay now".to_owned(),
                        None,
                    ),
                    (
                        OccurrenceRole::Mf2Declaration,
                        at(&text, "mf2`Hi`"),
                        "Hi".to_owned(),
                        None,
                    ),
                ],
                uses: vec![],
                exclusions: vec![],
                records: vec![
                    ("parameters-opaque", nth(&text, "params", 0)),
                    ("parameters-opaque", nth(&text, "params", 1)),
                ],
            }
        );
    }

    #[test]
    fn an_exclusion_keeps_its_decoded_reason() {
        let (text, seen) =
            seen("noIntent(brand, 'Product\\x20name')\nnoIntent(comment, `User content`)\n");
        assert_eq!(
            seen,
            Seen {
                declarations: vec![],
                uses: vec![],
                exclusions: vec![
                    (
                        at(&text, "noIntent(brand, 'Product\\x20name')"),
                        "Product name".to_owned()
                    ),
                    (
                        at(&text, "noIntent(comment, `User content`)"),
                        "User content".to_owned()
                    ),
                ],
                records: vec![],
            }
        );
    }

    #[test]
    fn a_contradiction_is_reported_once_at_the_outer_call_and_neither_side_is_read() {
        let (text, seen) = seen(
            "intent(noIntent(value, 'Brand'))\nnoIntent(mf2`Pay`, 'Brand')\n\
             noIntent(intent('Pay'), 'Brand')\n",
        );
        let nested = "explicit-forms-nested";
        assert_eq!(
            seen,
            Seen {
                declarations: vec![],
                uses: vec![],
                exclusions: vec![],
                // The inner form was claimed by the outer one: it is neither
                // read again nor reported as a use of an intrinsic.
                records: vec![
                    (nested, at(&text, "intent(noIntent(value, 'Brand'))")),
                    (nested, at(&text, "noIntent(mf2`Pay`, 'Brand')")),
                    (nested, at(&text, "noIntent(intent('Pay'), 'Brand')")),
                ],
            }
        );
    }

    #[test]
    fn an_identifier_is_resolved_by_what_its_binding_names() {
        let (text, seen) = seen(
            "import { shared } from './messages'\n\
             const tagged = mf2`Tagged ${x}`\n\
             const greeting = mf2`Hi`\n\
             const alias = greeting\n\
             const plain = 'Pay now'\n\
             let changing = greeting\n\
             const first = second\n\
             const second = first\n\
             intent(tagged)\n\
             intent(alias)\n\
             intent(shared)\n\
             intent(plain)\n\
             intent(changing)\n\
             intent(first)\n\
             intent(intent)\n\
             intent(undeclared)\n",
        );
        let (itself, _) = at(&text, "intent(intent)");
        assert_eq!(
            seen,
            Seen {
                declarations: vec![(
                    OccurrenceRole::Mf2Declaration,
                    at(&text, "mf2`Hi`"),
                    "Hi".to_owned(),
                    None,
                )],
                uses: vec![],
                exclusions: vec![],
                records: vec![
                    // The tag reported why it is no declaration, so the use
                    // of its binding adds nothing.
                    ("template-substitution", at(&text, "mf2`Tagged ${x}`")),
                    // Renaming a declaration reads it as a value.
                    ("declaration-read", nth(&text, "greeting", 1)),
                    ("declaration-read", nth(&text, "greeting", 2)),
                    ("declaration-alias", nth(&text, "alias", 1)),
                    ("module-reference", nth(&text, "shared", 1)),
                    // A `const` holding anything but a tag is a value.
                    ("message-dynamic", nth(&text, "plain", 1)),
                    ("message-dynamic", nth(&text, "changing", 1)),
                    // An alias cycle ends; it names no declaration.
                    ("message-dynamic", nth(&text, "first", 2)),
                    // The intrinsic is reported where it is used, once.
                    ("intrinsic-use-unsupported", (itself + 7, itself + 13)),
                    ("message-dynamic", at(&text, "undeclared")),
                ],
            }
        );
    }

    #[test]
    fn a_conditional_source_uses_every_declaration_it_chooses_among() {
        let (text, seen) = seen(
            "const loading = mf2`Loading`\n\
             const done = mf2`Done`\n\
             const failed = mf2`Failed`\n\
             intent(pending ? loading : done)\n\
             intent(a ? loading : b ? done : failed, {})\n\
             intent(pending ? done : done)\n",
        );
        assert_eq!(
            seen.uses,
            [
                (
                    at(&text, "intent(pending ? loading : done)"),
                    vec![0, 1],
                    true,
                    vec![]
                ),
                (
                    at(&text, "intent(a ? loading : b ? done : failed, {})"),
                    vec![0, 1, 2],
                    true,
                    vec![]
                ),
                // The same declaration chosen twice is one alternative.
                (
                    at(&text, "intent(pending ? done : done)"),
                    vec![1],
                    true,
                    vec![]
                ),
            ]
        );
        assert_eq!(seen.records, []);
    }

    #[test]
    fn a_conditional_with_another_alternative_is_no_use() {
        let (text, seen) = seen(
            "import { shared } from './messages'\n\
             const done = mf2`Done`\n\
             const alias = done\n\
             const tagged = mf2`Tagged ${x}`\n\
             intent(pending ? 'Loading' : done)\n\
             intent(pending ? label() : done)\n\
             intent(pending ? shared : done)\n\
             intent(pending ? alias : done)\n\
             intent(pending ? tagged : done)\n\
             intent(pending ? undeclared : done)\n\
             intent(done || shared)\n",
        );
        // A use stands only when every alternative is a declaration.
        assert_eq!(seen.uses, []);
        assert_eq!(
            seen.records,
            [
                // Renaming a declaration reads it as a value.
                ("declaration-read", nth(&text, "done", 1)),
                // The tag reported why it is no declaration, so choosing it
                // adds nothing.
                ("template-substitution", at(&text, "mf2`Tagged ${x}`")),
                ("conditional-selection", at(&text, "'Loading'")),
                ("conditional-selection", at(&text, "label()")),
                ("module-reference", nth(&text, "shared", 1)),
                ("declaration-alias", nth(&text, "alias", 1)),
                ("message-dynamic", at(&text, "undeclared")),
                ("conditional-selection", at(&text, "done || shared")),
            ]
        );
    }

    #[test]
    fn a_declaration_read_as_the_condition_of_a_message_is_a_read() {
        let text = format!(
            "{PRELUDE}const greeting = mf2`Hello`\n\
             const bye = mf2`Bye`\n\
             intent(greeting ? greeting : bye)\n\
             intent(ok ? greeting : bye)\n\
             intent(bye ? 'Hi' : greeting)\n"
        );
        let seen = seen_as(Grammar::JsModule, &text);
        // The condition of an accepted message; a message of a form that is
        // reported, as a conditional with a literal is, adds no read.
        assert_eq!(
            seen.records,
            [
                ("declaration-read", nth(&text, "greeting", 1)),
                ("conditional-selection", at(&text, "'Hi'")),
            ]
        );
        assert_eq!(seen.uses.len(), 2);
    }

    #[test]
    fn a_declaration_is_read_only_as_a_message_or_in_an_export() {
        let text = format!(
            "{PRELUDE}const greeting = mf2`Hello {{$name}}!`\n\
             const bye = mf2`Bye {{$name}}!`\n\
             intent(greeting, {{ name }})\n\
             intent(ok ? greeting : bye, {{ name }})\n\
             intent(wrap(greeting))\n\
             export {{ greeting, bye as farewell }}\n\
             export default greeting\n\
             type Greeting = typeof greeting\n\
             show(greeting)\n\
             const copy = {{ text: bye }}\n\
             intent('Hi {{$x}}', {{ x: greeting }})\n\
             noIntent(bye, 'why')\n"
        );
        let seen = seen_as(Grammar::TsModule, &text);
        let reads: Vec<_> = seen
            .records
            .iter()
            .filter(|(detail, _)| *detail == "declaration-read")
            .map(|(_, range)| *range)
            .collect();
        assert_eq!(
            reads,
            [
                nth(&text, "greeting", 7),
                nth(&text, "bye", 3),
                nth(&text, "greeting", 8),
                nth(&text, "bye", 4),
            ]
        );
        // A read inside a message the form of which is reported is no read
        // of its own.
        assert!(seen
            .records
            .contains(&("message-dynamic", at(&text, "wrap(greeting)"))));
        // The two uses of the declarations, and the literal's.
        assert_eq!(seen.uses.len(), 3);
    }

    #[test]
    fn a_default_export_of_a_declaration_reads_it_through_parentheses() {
        let text = format!("{PRELUDE}const greeting = mf2`Hi`\nexport default (greeting)\n");
        let seen = seen_as(Grammar::JsModule, &text);
        assert_eq!(seen.records, []);
    }

    #[test]
    fn a_type_position_names_an_intrinsic_without_using_it() {
        let text = format!(
            "{PRELUDE}const kind = typeof intent\ntype Kind = typeof mf2\nintent<string>('Pay now')\n"
        );
        let seen = seen_as(Grammar::TsModule, &text);
        let (use_of, _) = at(&text, "typeof intent");
        // A value read of the intrinsic is reported; a type query is not, and
        // type arguments leave a direct call direct.
        assert_eq!(
            seen,
            Seen {
                declarations: vec![(
                    OccurrenceRole::IntentLiteral,
                    at(&text, "'Pay now'"),
                    "Pay now".to_owned(),
                    Some(vec![]),
                )],
                uses: vec![(
                    at(&text, "intent<string>('Pay now')"),
                    vec![0],
                    false,
                    vec![]
                )],
                exclusions: vec![],
                records: vec![("intrinsic-use-unsupported", (use_of + 7, use_of + 13))],
            }
        );
    }

    /// Recognize `text` with a probe that stops at call `stop_at`, returning
    /// whether recognition ran and how many times the probe was asked.
    fn probed(text: &str, stop_at: Option<u32>) -> (Result<(), ProducerFailure>, u32) {
        let asked = Cell::new(0);
        let probe = || {
            asked.set(asked.get() + 1);
            stop_at.is_some_and(|stop| asked.get() >= stop)
        };
        let result = run(Grammar::JsModule, text, &generous(), &probe).map(|_| ());
        (result, asked.get())
    }

    #[test]
    fn the_walk_asks_the_probe_once_per_interval_and_never_after_a_stop() {
        // Too few nodes for the walk to ask at all.
        let small = format!("{PRELUDE}intent('Pay now')\n");
        assert_eq!(probed(&small, Some(1)), (Ok(()), 0));

        // The interval counts the nodes the walk enters. Identifier
        // references are read without being entered, so each call below
        // enters three nodes: its statement, the call, and the literal.
        let mut body = String::new();
        for index in 0..800 {
            writeln!(body, "intent('Message {index}')").expect("writing to a string");
        }
        let large = format!("{PRELUDE}{body}");
        let (finished, asked) = probed(&large, None);
        assert_eq!(finished, Ok(()));
        assert_eq!(asked, 2, "2,400 entered nodes span two intervals");
        for stop_at in 1..=asked {
            assert_eq!(
                probed(&large, Some(stop_at)),
                (Err(ProducerFailure::Cancelled), stop_at),
                "stopping at {stop_at}"
            );
        }
    }

    #[test]
    fn what_one_unit_hands_over_is_bounded_exactly() {
        let run_with = |body: &str, limits: &JsAuthoringLimits| {
            run(
                Grammar::JsModule,
                &format!("{PRELUDE}{body}"),
                limits,
                &|| false,
            )
            .map(|_| ())
        };
        let declarations = "intent('One')\nintent('Two')\n";
        let mut limits = generous();
        limits.authoring.declarations = 2;
        assert_eq!(run_with(declarations, &limits), Ok(()));
        limits.authoring.declarations = 1;
        assert_eq!(
            run_with(declarations, &limits),
            Err(ProducerFailure::Authoring(AuthoringFailure::Limit(
                AuthoringLimitKind::Declarations
            )))
        );

        // Uses of a shared declaration count when they are resolved.
        let uses = "const shared = mf2`Shared`\nintent(shared)\nintent(shared)\n";
        let mut limits = generous();
        limits.references = 2;
        assert_eq!(run_with(uses, &limits), Ok(()));
        limits.references = 1;
        assert_eq!(
            run_with(uses, &limits),
            Err(ProducerFailure::Limit(JsLimitKind::References))
        );

        let exclusions = "noIntent(a, 'One')\nnoIntent(b, 'Two')\n";
        let mut limits = generous();
        limits.exclusions = 2;
        assert_eq!(run_with(exclusions, &limits), Ok(()));
        limits.exclusions = 1;
        assert_eq!(
            run_with(exclusions, &limits),
            Err(ProducerFailure::Limit(JsLimitKind::Exclusions))
        );
    }
}
