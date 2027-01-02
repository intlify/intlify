// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! Recognizing ordinary UI text assigned to a proven DOM receiver.
//!
//! The profile admits five sinks on a receiver that starts at
//! `document.querySelector()` or `document.createElement()` with one static
//! string, on the standard `document`: a static literal assigned with `=` to
//! `textContent`, `ariaLabel`, `title`, `placeholder` or `alt`, or passed to
//! `setAttribute` after one of `aria-label`, `title`, `placeholder` or `alt`
//! written as a static string. The receiver is followed through `const`
//! aliases in the same function, and its evidence has to hold on every path
//! that reaches the write. Such a literal is displayed text: it becomes a
//! `ui-literal` declaration whose usage names the sink, `text-content` or the
//! attribute, used where it is written. A literal without a letter, such as
//! an empty one, shows no text, so it becomes nothing, and is not reported
//! even where the receiver is not proven.
//!
//! A conditional expression is read branch by branch when every branch is a
//! literal, an explicit `intent()` or `noIntent()`, or such a conditional:
//! each literal branch is displayed text of its own, used where it is
//! written, and the condition stays as it is. A branch of any other form
//! makes the whole value dynamic.
//!
//! Nothing here is guessed, and no known destination of UI text is left
//! unlocalized without a word: what is written to one is a literal the
//! analysis localizes there, explicit authoring, which its own recognizer
//! already read, a value traced to it, or no text at all, and anything else
//! is reported. A computed value is reported as one, whatever its receiver
//! is. A literal is reported where its receiver is not proven: the origin
//! is known and its evidence cannot be established, or the receiver has no
//! known origin, such as a parameter or `this.el`. So is a value shown
//! through a DOM API the profile localizes nothing at, such as `alert()`,
//! `append()` or `document.title`. Of markup that is shown, as at `innerHTML`,
//! each text written in it is reported where it is, and the first of the
//! values put in it that nothing says is localized, or is no text. Only a
//! write that may be no element's is left alone and counted: `title` and the
//! other three attribute properties of a receiver with no known origin.

mod flow;
mod survey;
mod tables;
mod traced;

pub use traced::Traced;

use std::collections::{BTreeMap, BTreeSet};

use intlify_authoring::{OccurrenceRole, ReasonFamily};
use oxc_allocator::Vec as ArenaVec;
use oxc_ast::ast::{ArrowFunctionExpression, Function, Program, Statement};
use oxc_ast_visit::{walk, Visit};
use oxc_semantic::{ScopeFlags, Scoping, SymbolId};
use oxc_span::Span;

use self::flow::{Root, Verdict};
use self::survey::{
    key, Branch, Candidate, Key, Receiver, Shown, Survey, Tracking, Unestablished, Unfollowed,
    Value,
};
use self::tables::{table_uses, TableUse};
pub(crate) use self::traced::Traces;
use crate::binding::IntrinsicSymbols;
use crate::cooked::{settle, CookFailure, Cooked};
use crate::detail;
use crate::limits::{JsAuthoringLimits, JsLimitKind};
use crate::parse::Parsed;
use crate::producer::annotation::Annotation;
use crate::producer::candidate::{Declared, Source, Target, Used};
use crate::producer::failure::ProducerFailure;
use crate::producer::report::Reporter;
use crate::profile::TEXT_CONTENT_USAGE;
use crate::span::{Ranges, SpanReporter};

/// What automatic recognition found in one unit.
#[derive(Debug, Default)]
pub(crate) struct Found {
    pub(crate) declarations: Vec<Declared>,
    /// Each use, with the index of its declaration in `declarations`.
    pub(crate) uses: Vec<Used>,
    /// Literals with text in them, written to a sink of a receiver with no
    /// known origin.
    pub(crate) outside_profile: u64,
    /// Steps every function's proof took, together.
    pub(crate) proof_steps: u64,
    pub(crate) places: Places,
}

/// The places of a unit that show what is written to them.
#[derive(Debug, Default)]
pub(crate) struct Places {
    /// The range of each report about markup, which decides about nothing
    /// that is written in it.
    pub(crate) markup: BTreeSet<(u64, u64)>,
    /// Each string and each template that is written as markup, or in it, to a
    /// place that shows it.
    pub(crate) written: BTreeSet<Key>,
    /// Those of them that hold some of a text that is reported, as nothing
    /// localizes it.
    pub(crate) left: BTreeSet<Key>,
    /// Each call of an intrinsic whose value is shown as text, whatever it
    /// reads as.
    pub(crate) plain: BTreeSet<Key>,
    /// Each value that is written to one of them.
    pub(crate) shown: BTreeSet<Key>,
}

/// What a unit's names are known to be.
pub(crate) struct Known<'k> {
    /// Its bindings of the authoring intrinsics.
    pub(crate) intrinsics: &'k IntrinsicSymbols,
    /// Its imported names that another unit says are traced to explicit
    /// authoring, by local name.
    pub(crate) imported: &'k BTreeMap<String, Traced>,
    /// Where it reads a declaration as a value, which is reported there
    /// already.
    pub(crate) declaration_reads: &'k BTreeSet<(u32, u32)>,
}

/// Recognize the proven sinks of one accepted unit.
pub(crate) fn recognize<C>(
    parsed: &Parsed<'_>,
    text: &str,
    script: bool,
    known: &Known<'_>,
    limits: &JsAuthoringLimits,
    reporter: &mut Reporter,
    cancelled: &C,
) -> Result<Found, ProducerFailure>
where
    C: Fn() -> bool + ?Sized,
{
    let Known {
        intrinsics,
        imported,
        declaration_reads,
    } = *known;
    let scoping = parsed.semantic.scoping();
    let root = scoping.root_scope_id();
    let imported: BTreeMap<SymbolId, Traced> = imported
        .iter()
        .filter_map(|(name, held)| {
            scoping
                .get_binding(root, name.as_str().into())
                .map(|symbol| (symbol, held.clone()))
        })
        .collect();
    let traces = Traces::of(parsed.program, scoping, intrinsics, &imported);
    let survey = survey::survey(
        parsed.program,
        text,
        script,
        scoping,
        intrinsics,
        &traces,
        limits,
    );
    if cancelled() {
        return Err(ProducerFailure::Cancelled);
    }
    let (roots, crowded) = roots(&survey, limits);
    let mut driver = Driver {
        roots: &roots,
        scoping,
        steps: limits.proof_steps,
        cancelled,
        verdicts: BTreeMap::new(),
        failure: None,
    };
    driver.visit_program(parsed.program);
    if let Some(failure) = driver.failure {
        return Err(failure);
    }
    let verdicts = driver.verdicts;

    let mut found = Found {
        outside_profile: survey.outside_profile,
        proof_steps: verdicts.values().map(|verdict| verdict.steps).sum(),
        ..Found::default()
    };
    for candidate in &survey.candidates {
        let evidence = evidence(&survey, candidate, &crowded, &verdicts);
        classify(candidate, evidence, declaration_reads, reporter, &mut found)?;
    }
    let candidates = survey.candidates.iter().map(|candidate| candidate.written);
    let unfollowed = survey.unfollowed.iter().map(|unfollowed| unfollowed.inner);
    let markup = survey.markup.iter().map(|markup| markup.inner);
    let shown = candidates.chain(unfollowed).chain(markup);
    found.places.shown = shown.map(key).collect();
    // A table a sink may read could be given any text there.
    let uses = table_uses(parsed.program, scoping, &traces, &found.places.shown);
    for (span, table_use) in uses {
        let reason = match table_use {
            TableUse::Written => detail::table_written(),
            TableUse::Stored => detail::table_stored(),
        };
        reporter.at(ReasonFamily::AuthoringFormUnsupported, reason, span)?;
    }
    // A declaration gives no text of its own, which its read says.
    let left = |value: &&Unfollowed| !declaration_reads.contains(&key(value.inner));
    for value in survey.unfollowed.iter().filter(left) {
        let reason = match value.shown {
            Shown::Text => detail::text_unfollowed(),
            Shown::Descriptor => detail::sink_descriptor(),
            Shown::Compound => detail::sink_compound_assignment(),
        };
        reporter.at(ReasonFamily::AuthoringFormUnsupported, reason, value.span)?;
        if value.as_markup {
            found.places.markup.insert(range(value.span));
        }
    }
    for markup in &survey.markup {
        let texts = markup
            .texts
            .iter()
            .map(|text| (*text, detail::markup_text()));
        let is_declared = |value: &&Unfollowed| value.shown == Shown::Descriptor;
        let values = || markup.values.iter().filter(left);
        let declared = values().filter(is_declared);
        let declared = declared.map(|value| (value.span, detail::sink_descriptor()));
        // `noIntent()` around the markup decides about all of its values, so
        // one report stands for them.
        let first = values().find(|value| !is_declared(value));
        let first = first.map(|value| (value.span, detail::markup_value()));
        for (span, reason) in texts.chain(declared).chain(first) {
            reporter.at(ReasonFamily::AuthoringFormUnsupported, reason, span)?;
            found.places.markup.insert(range(span));
        }
        let texts = Ranges::new(markup.texts.iter().copied().map(range).collect());
        let strings = || markup.strings.iter().copied();
        let left = strings().filter(|string| texts.meet(*string));
        found.places.left.extend(left.map(key));
        found.places.written.extend(strings().map(key));
    }
    found.places.plain = survey.plain;
    Ok(found)
}

/// The byte range of `span`.
fn range(span: Span) -> (u64, u64) {
    (span.start.into(), span.end.into())
}

/// Whether a candidate's receiver is proven where it is assigned.
#[derive(Debug, Clone, Copy)]
enum Evidence {
    Proven,
    Invalidated,
    Unestablished(Unestablished),
    Limit(JsLimitKind),
    /// The receiver has no known origin.
    Unknown,
}

fn evidence(
    survey: &Survey,
    candidate: &Candidate,
    crowded: &BTreeSet<Key>,
    verdicts: &BTreeMap<Key, Verdict>,
) -> Evidence {
    match candidate.receiver {
        Receiver::Direct { root } if survey.is_dynamic(root) => {
            Evidence::Unestablished(Unestablished::DynamicScope)
        }
        Receiver::Direct { .. } => Evidence::Proven,
        Receiver::Tracked { origin } => {
            let root = survey.origins[origin].root;
            if survey.is_dynamic(root) {
                return Evidence::Unestablished(Unestablished::DynamicScope);
            }
            if crowded.contains(&root) {
                return Evidence::Limit(JsLimitKind::TrackedOrigins);
            }
            match verdicts.get(&root) {
                Some(verdict) if verdict.exhausted => Evidence::Limit(JsLimitKind::ProofSteps),
                Some(verdict) if verdict.valid.get(&key(candidate.assignment)) == Some(&true) => {
                    Evidence::Proven
                }
                // A sink no walk reached, such as one in a class static
                // block, is not proven either.
                _ => Evidence::Invalidated,
            }
        }
        Receiver::Unestablished(reason) => Evidence::Unestablished(reason),
        Receiver::AliasChain => Evidence::Limit(JsLimitKind::AliasChain),
        Receiver::Unknown => Evidence::Unknown,
    }
}

/// Localize what one write shows, or report why it cannot be. What the value
/// is comes first: one that is no literal is no message wherever it is
/// written, so its receiver would add nothing to say.
fn classify(
    candidate: &Candidate,
    evidence: Evidence,
    declaration_reads: &BTreeSet<(u32, u32)>,
    reporter: &mut Reporter,
    found: &mut Found,
) -> Result<(), ProducerFailure> {
    let unsupported = ReasonFamily::AuthoringFormUnsupported;
    let assignment = candidate.assignment;
    if candidate.compound {
        return reporter.at(unsupported, detail::sink_compound_assignment(), assignment);
    }
    match &candidate.value {
        Value::Descriptor(span) => {
            return reporter.at(unsupported, detail::sink_descriptor(), *span);
        }
        // A declaration gives no text of its own, which its read says,
        // however it is wrapped.
        Value::Dynamic { inner, .. } if declaration_reads.contains(&key(*inner)) => {
            return Ok(());
        }
        Value::Dynamic { span, .. } => {
            let computed = if candidate.usage == TEXT_CONTENT_USAGE {
                detail::sink_value_dynamic()
            } else {
                detail::attribute_value_dynamic()
            };
            return reporter.at(unsupported, computed, *span);
        }
        // No branch shows text left as written.
        Value::Conditional(branches) if branches.is_empty() => return Ok(()),
        Value::Literal { .. } | Value::Conditional(_) => {}
    }
    match evidence {
        Evidence::Proven => match &candidate.value {
            Value::Literal { span, cooked } => {
                display(*span, cooked, assignment, candidate.usage, reporter, found)
            }
            Value::Conditional(branches) => {
                for Branch { span, cooked } in branches {
                    display(*span, cooked, *span, candidate.usage, reporter, found)?;
                }
                Ok(())
            }
            Value::Descriptor(_) | Value::Dynamic { .. } => Ok(()),
        },
        Evidence::Invalidated => reporter.at(
            unsupported,
            detail::receiver_evidence_invalidated(),
            assignment,
        ),
        Evidence::Unestablished(reason) => reporter.at(unsupported, reason.detail(), assignment),
        Evidence::Limit(kind) => reporter.at(
            ReasonFamily::AuthoringResourceLimit,
            detail::limit(kind),
            assignment,
        ),
        Evidence::Unknown => {
            reporter.at(unsupported, detail::receiver_unproven(), candidate.written)
        }
    }
}

/// Declare one displayed literal at `span`, with the usage of its sink, and
/// its use at `used`.
fn display(
    span: Span,
    cooked: &Result<Cooked, CookFailure>,
    used: Span,
    usage: &'static str,
    reporter: &mut Reporter,
    found: &mut Found,
) -> Result<(), ProducerFailure> {
    let Some(cooked) = settle(cooked.clone(), span, reporter)? else {
        return Ok(());
    };
    let occurrence = reporter.occurrence(span, OccurrenceRole::UiLiteral)?;
    found.declarations.push(Declared {
        occurrence,
        source: Source::Displayed { usage },
        text: cooked.text,
        input_map: cooked.input_map,
        // The assignment supplies no parameter, and a literal requires none.
        parameters: Some(Vec::new()),
        annotation: Annotation::Absent,
    });
    let used = reporter.occurrence(used, OccurrenceRole::Reference)?;
    found.uses.push(Used {
        occurrence: used,
        declarations: vec![Target::Local(found.declarations.len() - 1)],
        shared: false,
        parameters: Vec::new(),
        elements: None,
    });
    Ok(())
}

/// Prepare the walk of each function that has a followed sink.
///
/// Returns the prepared walks and the functions with more origins than one
/// function may track.
fn roots(survey: &Survey, limits: &JsAuthoringLimits) -> (BTreeMap<Key, Root>, BTreeSet<Key>) {
    let wanted: BTreeSet<Key> = survey
        .candidates
        .iter()
        .filter_map(|candidate| match candidate.receiver {
            Receiver::Tracked { origin } => Some(survey.origins[origin].root),
            _ => None,
        })
        .filter(|root| !survey.is_dynamic(*root))
        .collect();
    let mut roots = BTreeMap::new();
    let mut crowded = BTreeSet::new();
    for scope in wanted {
        let origins: Vec<usize> = survey
            .origins
            .iter()
            .enumerate()
            .filter(|(_, origin)| origin.root == scope)
            .map(|(index, _)| index)
            .collect();
        if origins.len() as u64 > limits.tracked_origins {
            crowded.insert(scope);
            continue;
        }
        let bit_of: BTreeMap<usize, usize> = origins
            .iter()
            .enumerate()
            .map(|(bit, &origin)| (origin, bit))
            .collect();
        let bits = |origins: &BTreeSet<usize>| -> Vec<usize> {
            origins
                .iter()
                .filter_map(|origin| bit_of.get(origin).copied())
                .collect()
        };
        let symbols = survey
            .bindings
            .iter()
            .filter_map(|(&symbol, tracking)| match *tracking {
                Tracking::Tracked { origin, root, .. } if root == scope => {
                    bit_of.get(&origin).map(|&bit| (symbol, bit))
                }
                _ => None,
            })
            .collect();
        let fresh = survey
            .bindings
            .iter()
            .filter_map(|(&symbol, tracking)| match *tracking {
                Tracking::Tracked {
                    origin,
                    root,
                    depth: 0,
                } if root == scope && survey.origins[origin].fresh => {
                    bit_of.get(&origin).map(|&bit| (symbol, bit))
                }
                _ => None,
            })
            .collect();
        let captures = survey
            .captures
            .iter()
            .map(|(&nested, origins)| (nested, bits(origins)))
            .filter(|(_, bits)| !bits.is_empty())
            .collect();
        let hoisted = survey.hoisted.get(&scope).map(&bits).unwrap_or_default();
        let sinks = survey
            .candidates
            .iter()
            .filter_map(|candidate| match candidate.receiver {
                Receiver::Tracked { origin } if survey.origins[origin].root == scope => bit_of
                    .get(&origin)
                    .map(|&bit| (key(candidate.assignment), bit)),
                _ => None,
            })
            .collect();
        roots.insert(
            scope,
            Root {
                width: origins.len(),
                symbols,
                fresh,
                captures,
                hoisted,
                exported: survey.exported.clone(),
                sinks,
            },
        );
    }
    (roots, crowded)
}

/// Walks the unit to reach each prepared function and analyze it.
struct Driver<'d, C: ?Sized> {
    roots: &'d BTreeMap<Key, Root>,
    scoping: &'d Scoping,
    steps: u64,
    cancelled: &'d C,
    verdicts: BTreeMap<Key, Verdict>,
    failure: Option<ProducerFailure>,
}

impl<C> Driver<'_, C>
where
    C: Fn() -> bool + ?Sized,
{
    fn run<'a>(&mut self, scope: Key, statements: &ArenaVec<'a, Statement<'a>>) {
        if self.failure.is_some() {
            return;
        }
        let Some(root) = self.roots.get(&scope) else {
            return;
        };
        match flow::analyze(statements, root, self.scoping, self.steps, self.cancelled) {
            Ok(verdict) => {
                self.verdicts.insert(scope, verdict);
            }
            Err(failure) => self.failure = Some(failure),
        }
    }
}

impl<'a, C> Visit<'a> for Driver<'_, C>
where
    C: Fn() -> bool + ?Sized,
{
    fn visit_program(&mut self, program: &Program<'a>) {
        self.run(key(program.span), &program.body);
        walk::walk_program(self, program);
    }

    fn visit_function(&mut self, function: &Function<'a>, flags: ScopeFlags) {
        if let Some(body) = &function.body {
            self.run(key(function.span), &body.statements);
        }
        walk::walk_function(self, function, flags);
    }

    fn visit_arrow_function_expression(&mut self, arrow: &ArrowFunctionExpression<'a>) {
        self.run(key(arrow.span), &arrow.body.statements);
        walk::walk_arrow_function_expression(self, arrow);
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
    use intlify_authoring::{Diagnostic, Severity};

    /// Run automatic recognition over `text`, returning what it found and
    /// each record as a detail and a range.
    /// Each record, as its detail and range.
    type Records = Vec<(&'static str, (u64, u64))>;

    /// Run automatic recognition over `text`, returning what it found and
    /// every record.
    fn recognized(text: &str, limits: &JsAuthoringLimits) -> (Found, Box<[Diagnostic]>) {
        recognized_with(text, limits, &BTreeMap::new())
    }

    /// Run automatic recognition over `text`, whose imported names hold what
    /// `imported` says.
    fn recognized_with(
        text: &str,
        limits: &JsAuthoringLimits,
        imported: &BTreeMap<String, Traced>,
    ) -> (Found, Box<[Diagnostic]>) {
        let allocator = Allocator::default();
        let parsed = parse(&allocator, text, Grammar::JsModule);
        let mut reporter = reporter(text);
        let intrinsics = binding::scan(parsed.program, &bindings(), &mut reporter).unwrap();
        let found = recognize(
            &parsed,
            text,
            false,
            &Known {
                intrinsics: &intrinsics,
                imported,
                declaration_reads: &BTreeSet::new(),
            },
            limits,
            &mut reporter,
            &|| false,
        )
        .expect("recognition runs");
        (found, reporter.into_diagnostics())
    }

    fn found(text: &str, limits: &JsAuthoringLimits) -> (Found, Records) {
        found_with(text, limits, &BTreeMap::new())
    }

    fn found_with(
        text: &str,
        limits: &JsAuthoringLimits,
        imported: &BTreeMap<String, Traced>,
    ) -> (Found, Records) {
        let (found, diagnostics) = recognized_with(text, limits, imported);
        let records = diagnostics
            .iter()
            .map(|record| {
                let intlify_authoring::Location::Region(region) = record.location() else {
                    panic!("a record points into the unit");
                };
                (
                    record.detail().expect("a detail").as_str(),
                    (region.range().start(), region.range().end()),
                )
            })
            .collect();
        (found, records)
    }

    #[test]
    fn a_proven_literal_is_declared_as_displayed_text_and_used_where_assigned() {
        let text = "const pay = document.querySelector('#pay')\npay.textContent = 'Pay\\x20now'\n\
                    element.textContent = 'Outside'\n";
        let (found, records) = found(text, &generous());
        // The receiver with no known origin stops at its text.
        assert_eq!(records, [("receiver-unproven", at(text, "'Outside'"))]);
        let [declared] = &found.declarations[..] else {
            panic!("one declaration");
        };
        assert_eq!(
            declared.source,
            Source::Displayed {
                usage: TEXT_CONTENT_USAGE
            }
        );
        assert_eq!(declared.text, "Pay now");
        assert_eq!(declared.occurrence.role(), OccurrenceRole::UiLiteral);
        let range = declared.occurrence.range();
        assert_eq!((range.start(), range.end()), at(text, "'Pay\\x20now'"));
        assert_eq!(declared.parameters.as_deref(), Some(&[][..]));
        let [used] = &found.uses[..] else {
            panic!("one use");
        };
        assert_eq!(used.declarations, [Target::Local(0)]);
        assert!(!used.shared && used.parameters.is_empty());
        let range = used.occurrence.range();
        assert_eq!(
            (range.start(), range.end()),
            at(text, "pay.textContent = 'Pay\\x20now'")
        );
        assert_eq!(found.outside_profile, 1);
    }

    #[test]
    fn a_literal_without_a_letter_declares_nothing_and_a_letter_makes_a_message() {
        let text = "const pay = document.querySelector('#pay')\npay.textContent = ''\n\
                    pay.textContent = ``\npay.textContent = ' '\npay.textContent = 0\n\
                    pay.textContent = '4 h'\n";
        let (found, records) = found(text, &generous());
        assert_eq!(records, []);
        let [declared] = &found.declarations[..] else {
            panic!("one declaration");
        };
        assert_eq!(declared.text, "4 h");
        assert_eq!(found.uses.len(), 1);
    }

    #[test]
    fn each_literal_branch_of_a_conditional_is_displayed_text_used_where_written() {
        let text = "const status = document.querySelector('#status')\n\
                    status.textContent = pending ? 'Loading' : done ? 'Done' : ''\n";
        let (found, records) = found(text, &generous());
        assert_eq!(records, []);
        let texts: Vec<&str> = found.declarations.iter().map(|d| d.text.as_str()).collect();
        // The empty branch shows no text and is not declared.
        assert_eq!(texts, ["Loading", "Done"]);
        let uses: Vec<(u64, u64)> = found
            .uses
            .iter()
            .map(|used| {
                (
                    used.occurrence.range().start(),
                    used.occurrence.range().end(),
                )
            })
            .collect();
        assert_eq!(uses, [at(text, "'Loading'"), at(text, "'Done'")]);
        assert_eq!(
            found
                .uses
                .iter()
                .map(|used| used.declarations.clone())
                .collect::<Vec<_>>(),
            [vec![Target::Local(0)], vec![Target::Local(1)]]
        );
    }

    #[test]
    fn a_conditional_is_read_through_parentheses() {
        let text = "const status = document.querySelector('#status')\n\
                    status.textContent = (pending ? ('Loading') : 'Done')\n";
        let (found, records) = found(text, &generous());
        assert_eq!(records, []);
        let texts: Vec<&str> = found.declarations.iter().map(|d| d.text.as_str()).collect();
        assert_eq!(texts, ["Loading", "Done"]);
    }

    #[test]
    fn explicit_branches_are_left_to_their_recognizer() {
        let text = "import { intent, noIntent } from 'fixture-authoring'\n\
                    const status = document.querySelector('#status')\n\
                    status.textContent = pending ? intent('Loading') : noIntent(detail, 'Server text')\n\
                    status.textContent = pending ? intent('Busy') : 'Idle'\n";
        let (found, records) = found(text, &generous());
        assert_eq!(records, []);
        let texts: Vec<&str> = found.declarations.iter().map(|d| d.text.as_str()).collect();
        assert_eq!(texts, ["Idle"]);
    }

    #[test]
    fn values_traced_to_explicit_authoring_are_taken_at_a_proven_sink() {
        let text = "import { intent, noIntent } from 'fixture-authoring'\n\
                    const status = document.querySelector('#status')\n\
                    status.textContent = save\n\
                    status.textContent = labels.cancel\n\
                    status.title = labels.form.title\n\
                    status.textContent = unread(3)\n\
                    status.textContent = shout('Ada')\n\
                    status.textContent = either(true)\n\
                    status.textContent = flag ? save : labels.cancel\n\
                    status.textContent = flag ? 'Idle' : renamed\n\
                    const save = intent('Save')\n\
                    const renamed = save\n\
                    const labels = { cancel: intent('Cancel'), form: { title: noIntent('Form', 'Debug') } }\n\
                    function unread(count) { return intent('{$count} unread', { count }) }\n\
                    const shout = (who) => intent('Hi {$who}', { who })\n\
                    function either(flag) { if (flag) { return unread(1) } return save }\n";
        let (found, records) = found(text, &generous());
        assert_eq!(records, []);
        let texts: Vec<&str> = found.declarations.iter().map(|d| d.text.as_str()).collect();
        assert_eq!(texts, ["Idle"]);
    }

    #[test]
    fn a_value_reached_another_way_is_not_traced() {
        let text = "import { intent } from 'fixture-authoring'\n\
                    const save = intent('Save')\n\
                    let later = intent('Later')\n\
                    const list = [intent('A')]\n\
                    const partial = { cancel: intent('Cancel'), count: 3 }\n\
                    const methods = { label() { return intent('x') } }\n\
                    async function fetched() { return intent('x') }\n\
                    function* produced() { yield intent('x') }\n\
                    function passed(text) { return text }\n\
                    function quiet() { intent('x') }\n\
                    const status = document.querySelector('#status')\n\
                    status.textContent = later\n\
                    status.textContent = list[0]\n\
                    status.textContent = partial.cancel\n\
                    status.textContent = methods.label()\n\
                    status.textContent = fetched()\n\
                    status.textContent = produced()\n\
                    status.textContent = passed(save)\n\
                    status.textContent = quiet()\n\
                    status.textContent += save\n";
        let (_, records) = found(text, &generous());
        let details: Vec<&str> = records.iter().map(|(detail, _)| *detail).collect();
        assert_eq!(
            details,
            [
                "sink-value-dynamic",
                "sink-value-dynamic",
                "sink-value-dynamic",
                "sink-value-dynamic",
                "sink-value-dynamic",
                "sink-value-dynamic",
                "sink-value-dynamic",
                "sink-value-dynamic",
                "sink-compound-assignment",
            ]
        );
    }

    #[test]
    fn code_that_writes_a_property_of_a_table_is_reported() {
        let text = "import { intent } from 'fixture-authoring'\n\
                    const labels = { save: intent('Save'), form: { title: intent('Title') } }\n\
                    const alias = labels\n\
                    labels.save = 'x'\n\
                    delete labels.form.title\n\
                    alias.save += '!'\n\
                    ;[labels.form.title] = ['y']\n\
                    labels['save']++\n\
                    const other = { a: 1 }\n\
                    other.a = 2\n\
                    Object.assign(labels.form, other)\n\
                    Object.assign(other, { a: 3 })\n";
        let (_, records) = found(text, &generous());
        // `member` where it starts `context`, which occurs once.
        let inside = |context: &str, member: &str| {
            let (start, _) = at(text, context);
            let start = start + context.find(member).expect("the member is in the context") as u64;
            (start, start + member.len() as u64)
        };
        assert_eq!(
            records,
            [
                ("table-written", inside("labels.save = 'x'", "labels.save")),
                (
                    "table-written",
                    inside("delete labels.form.title", "labels.form.title")
                ),
                ("table-written", at(text, "alias.save")),
                (
                    "table-written",
                    inside("[labels.form.title] =", "labels.form.title")
                ),
                ("table-written", at(text, "labels['save']")),
                (
                    "table-written",
                    at(text, "Object.assign(labels.form, other)")
                ),
            ]
        );
    }

    #[test]
    fn a_table_put_in_another_object_is_reported_where_it_is_given() {
        let text = "import { intent } from 'fixture-authoring'\n\
                    const labels = { save: intent('Save'), form: { title: intent('Title') } }\n\
                    export function open(page) {\n  \
                    page.labels = labels\n  \
                    page.title = labels.form.title\n  \
                    page.copy = { ...labels.form }\n\
                    }\n";
        let (_, records) = found(text, &generous());
        let (start, end) = at(text, "page.labels = labels");
        assert_eq!(
            records,
            [("table-stored", (start + "page.labels = ".len() as u64, end))]
        );
    }

    #[test]
    fn a_table_that_is_shown_is_reported_as_a_shown_value_only() {
        // What is shown is made text, so no object holds the table.
        let text = "import { intent } from 'fixture-authoring'\n\
                    const labels = { save: intent('Save'), form: { title: intent('Title') } }\n\
                    const status = document.querySelector('#status')\n\
                    status.textContent = labels\n\
                    status.innerHTML = labels.form\n";
        let (_, records) = found(text, &generous());
        let value = |write: &str, value: &str| {
            let (_, end) = at(text, &format!("{write}{value}"));
            (end - value.len() as u64, end)
        };
        assert_eq!(
            records,
            [
                ("sink-value-dynamic", value("textContent = ", "labels")),
                ("text-unfollowed", value("innerHTML = ", "labels.form")),
            ]
        );
    }

    #[test]
    fn a_table_that_is_shown_in_another_way_is_put_in_no_object() {
        for (write, detail) in [
            ("textContent = (labels)", "sink-value-dynamic"),
            ("innerHTML = (labels)", "text-unfollowed"),
            ("textContent ??= labels", "sink-compound-assignment"),
            ("innerHTML ??= labels", "text-unfollowed"),
            ("innerHTML ||= (labels)", "text-unfollowed"),
            ("innerHTML = `<p>${labels}</p>`", "markup-value"),
        ] {
            let text = format!(
                "import {{ intent }} from 'fixture-authoring'\n\
                 const labels = {{ save: intent('Save') }}\n\
                 const status = document.querySelector('#status')\n\
                 status.{write}\n"
            );
            let (_, records) = found(&text, &generous());
            let details: Vec<_> = records.iter().map(|(detail, _)| *detail).collect();
            assert_eq!(details, [detail], "{write}");
        }
    }

    #[test]
    fn a_table_that_is_shown_and_put_in_an_object_at_once_is_reported_as_both() {
        let text = "import { intent } from 'fixture-authoring'\n\
                    const labels = { save: intent('Save') }\n\
                    const status = document.querySelector('#status')\n\
                    cache.labels = status.textContent = labels\n";
        let (_, records) = found(text, &generous());
        let (_, end) = at(text, "textContent = labels");
        let value = (end - "labels".len() as u64, end);
        assert_eq!(
            records,
            [("sink-value-dynamic", value), ("table-stored", value)]
        );
    }

    #[test]
    fn a_write_of_a_table_is_a_form_the_build_does_not_take() {
        let text = "import { intent } from 'fixture-authoring'\n\
                    const labels = { save: intent('Save') }\n\
                    labels.save = 'x'\n";
        let (_, diagnostics) = recognized(text, &generous());
        let [written] = &diagnostics[..] else {
            panic!("one diagnostic: {diagnostics:?}");
        };
        assert_eq!(
            written.origin(),
            intlify_authoring::DiagnosticOrigin::Authoring(ReasonFamily::AuthoringFormUnsupported)
        );
        assert!(written.is_blocking());
    }

    #[test]
    fn an_imported_name_is_traced_as_the_build_says() {
        let text = "import { label, labels, title, other } from './shared'\n\
                    const status = document.querySelector('#status')\n\
                    status.textContent = label()\n\
                    status.textContent = labels.save\n\
                    status.textContent = title\n\
                    status.textContent = other\n\
                    labels.save = 'x'\n";
        let imported = BTreeMap::from([
            ("label".to_owned(), Traced::Function),
            (
                "labels".to_owned(),
                BTreeMap::from([("save".to_owned(), Traced::Value)]).into(),
            ),
            ("title".to_owned(), Traced::Value),
        ]);
        let (_, records) = found_with(text, &generous(), &imported);
        // The first `needle` after `after`, as a range.
        let after = |after: &str, needle: &str| {
            let start = text.find(after).expect("the context is in the text") + after.len();
            let start = start + text[start..].find(needle).expect("the needle follows");
            (start as u64, (start + needle.len()) as u64)
        };
        assert_eq!(
            records,
            [
                (
                    "sink-value-dynamic",
                    after("textContent = title\n", "other")
                ),
                ("table-written", after("= other\n", "labels.save")),
            ]
        );
    }

    #[test]
    fn a_branch_of_another_form_makes_the_value_dynamic() {
        let text = "const status = document.querySelector('#status')\n\
                    status.textContent = failed ? error.message : 'Done'\n\
                    status.textContent = a ? 'A' : b ? label() : 'C'\n\
                    status.textContent = c ? 'C' : (detail)\n\
                    status.textContent = name || 'Anonymous'\n";
        let (found, records) = found(text, &generous());
        assert!(found.declarations.is_empty());
        assert_eq!(
            records,
            [
                ("sink-value-dynamic", at(text, "error.message")),
                ("sink-value-dynamic", at(text, "label()")),
                ("sink-value-dynamic", at(text, "detail")),
                ("sink-value-dynamic", at(text, "name || 'Anonymous'")),
            ]
        );
    }

    #[test]
    fn a_conditional_at_an_unproven_receiver_is_reported_like_a_literal() {
        let text = "import { intent, noIntent } from 'fixture-authoring'\n\
                    export function render(pending) {\n  const status = document.querySelector('#status')\n  \
                    customize(status)\n  status.textContent = pending ? 'Loading' : 'Done'\n  \
                    status.textContent = pending ? intent('Busy') : noIntent(detail, 'Server text')\n  \
                    status.textContent = pending ? intent('Busy') : ''\n}\n";
        let (found, records) = found(text, &generous());
        // Explicit and empty branches show nothing a receiver could leave
        // unlocalized, so only the first conditional is reported.
        assert!(found.declarations.is_empty());
        assert_eq!(
            records,
            [(
                "receiver-evidence-invalidated",
                at(text, "status.textContent = pending ? 'Loading' : 'Done'")
            )]
        );
    }

    #[test]
    fn a_text_is_found_among_any_number_of_values_without_reading_them_again() {
        // Read again for each of them, they would take minutes. A value in so
        // many others takes more of the stack than a test has.
        let find = || {
            for value in ["''", "intent('Save')"] {
                for shown in [
                    format!("x ? {value} : ").repeat(4000) + "'Shown'",
                    "'Shown'".to_owned() + &format!(" || {value}").repeat(4000),
                ] {
                    let text = format!(
                        "import {{ intent }} from 'fixture-authoring'\n\
                         document.body.append({shown})\n"
                    );
                    let (_, records) = found(&text, &generous());
                    assert_eq!(records, [("text-unfollowed", at(&text, &shown))]);
                }
            }
        };
        let thread = std::thread::Builder::new().stack_size(1 << 28);
        thread.spawn(find).unwrap().join().unwrap();
    }

    #[test]
    fn an_empty_literal_is_not_reported_where_its_receiver_is_not_proven() {
        let text = "export function render() {\n  const pay = document.querySelector('#pay')\n  \
                    customize(pay)\n  pay.textContent = ''\n  pay.textContent = 'Pay'\n  \
                    pay.textContent = '\\uD800'\n}\n";
        let (found, records) = found(text, &generous());
        assert!(found.declarations.is_empty());
        // Only text that would be shown unlocalized is reported, a literal
        // that cannot be decoded included.
        assert_eq!(
            records,
            [
                (
                    "receiver-evidence-invalidated",
                    at(text, "pay.textContent = 'Pay'")
                ),
                (
                    "receiver-evidence-invalidated",
                    at(text, "pay.textContent = '\\uD800'")
                ),
            ]
        );
    }

    /// The text and usage of each declaration, in source order.
    fn texts_and_usages(found: &Found) -> Vec<(&str, &str)> {
        found
            .declarations
            .iter()
            .map(|declared| {
                let Source::Displayed { usage } = declared.source else {
                    panic!("displayed text");
                };
                (declared.text.as_str(), usage)
            })
            .collect()
    }

    #[test]
    fn each_attribute_property_is_a_sink_with_the_attribute_as_usage() {
        let text = "const field = document.querySelector('#field')\n\
                    field.ariaLabel = 'Label'\n\
                    field.title = 'Title'\n\
                    field.placeholder = 'Placeholder'\n\
                    field.alt = 'Alternative'\n";
        let (found, records) = found(text, &generous());
        assert_eq!(records, []);
        assert_eq!(
            texts_and_usages(&found),
            [
                ("Label", "aria-label"),
                ("Title", "title"),
                ("Placeholder", "placeholder"),
                ("Alternative", "alt"),
            ]
        );
        let uses: Vec<(u64, u64)> = found
            .uses
            .iter()
            .map(|used| {
                (
                    used.occurrence.range().start(),
                    used.occurrence.range().end(),
                )
            })
            .collect();
        assert_eq!(uses[1], at(text, "field.title = 'Title'"));
    }

    #[test]
    fn a_set_attribute_call_naming_an_attribute_sink_is_a_sink() {
        let text = "const field = document.querySelector('#field')\n\
                    field.setAttribute('aria-label', 'Label')\n\
                    field.setAttribute(`title`, 'Title')\n\
                    field.setAttribute('placeholder', pending ? 'Wait' : '')\n\
                    field.setAttribute('alt', 'Alternative')\n";
        let (found, records) = found(text, &generous());
        assert_eq!(records, []);
        assert_eq!(
            texts_and_usages(&found),
            [
                ("Label", "aria-label"),
                ("Title", "title"),
                ("Wait", "placeholder"),
                ("Alternative", "alt"),
            ]
        );
        // A literal is used where the call is; a branch where it is written.
        let uses: Vec<(u64, u64)> = found
            .uses
            .iter()
            .map(|used| {
                (
                    used.occurrence.range().start(),
                    used.occurrence.range().end(),
                )
            })
            .collect();
        assert_eq!(
            uses[0],
            at(text, "field.setAttribute('aria-label', 'Label')")
        );
        assert_eq!(uses[2], at(text, "'Wait'"));
    }

    #[test]
    fn other_attributes_spellings_and_calls_are_outside_the_profile() {
        let text = "const field = document.querySelector('#field')\n\
                    field.setAttribute('data-label', 'Data')\n\
                    field.setAttribute('Title', 'Spelled')\n\
                    field.setAttribute(name, 'Named')\n\
                    field.setAttribute('title')\n\
                    field.setAttribute('title', 'Extra', 'argument')\n\
                    field.setAttribute(...pair)\n\
                    field.setAttribute?.('title', 'Optional')\n\
                    field?.setAttribute('title', 'Optional receiver')\n\
                    field.setAttribute('textContent', 'Text')\n\
                    field.toggleAttribute('title', 'Toggled')\n\
                    field.className = 'Class'\n\
                    field.ariaDescription = 'Description'\n";
        let (found, records) = found(text, &generous());
        // An attribute sink spelled in another case, set with more arguments
        // or through an optional call is outside the profile too, and what
        // it sets stops there as text shown outside the profile, as an
        // attribute a reader is told does.
        assert_eq!(
            records,
            [
                ("text-unfollowed", at(text, "'Spelled'")),
                ("text-unfollowed", at(text, "'Extra'")),
                ("text-unfollowed", at(text, "'Optional'")),
                ("text-unfollowed", at(text, "'Optional receiver'")),
                ("text-unfollowed", at(text, "'Description'")),
            ]
        );
        assert!(found.declarations.is_empty());
        assert_eq!(found.outside_profile, 0);
    }

    #[test]
    fn an_attribute_sink_follows_the_text_content_value_rules() {
        let text = "import { intent, noIntent } from 'fixture-authoring'\n\
                    const field = document.querySelector('#field')\n\
                    field.title = label\n\
                    field.setAttribute('alt', describe())\n\
                    field.ariaLabel += 'More'\n\
                    field.title = intent('Explicit')\n\
                    field.setAttribute('placeholder', noIntent(hint, 'Server text'))\n";
        let (found, records) = found(text, &generous());
        assert!(found.declarations.is_empty());
        assert_eq!(
            records,
            [
                ("attribute-value-dynamic", at(text, "label")),
                ("attribute-value-dynamic", at(text, "describe()")),
                (
                    "sink-compound-assignment",
                    at(text, "field.ariaLabel += 'More'")
                ),
            ]
        );
    }

    #[test]
    fn a_value_computed_at_run_time_stops_at_an_attribute_as_at_text_content() {
        let text = "const field = document.querySelector('#field')\n\
                    field.title = record.name\n\
                    field.setAttribute('aria-label', label())\n\
                    field.placeholder = failed ? error.message : 'Search'\n\
                    field.alt = name || 'Logo'\n\
                    field.textContent = record.name\n";
        let (found, diagnostics) = recognized(text, &generous());
        // No branch of the value is declared.
        assert!(found.declarations.is_empty());
        assert!(found.uses.is_empty());
        let records: Vec<(&str, Severity)> = diagnostics
            .iter()
            .map(|record| (record.detail().unwrap().as_str(), record.severity()))
            .collect();
        assert_eq!(
            records,
            [
                ("attribute-value-dynamic", Severity::Error),
                ("attribute-value-dynamic", Severity::Error),
                ("attribute-value-dynamic", Severity::Error),
                ("attribute-value-dynamic", Severity::Error),
                ("sink-value-dynamic", Severity::Error),
            ]
        );
    }

    #[test]
    fn an_attribute_sink_of_an_unproven_receiver_is_reported() {
        let text =
            "export function render() {\n  const field = document.querySelector('#field')\n  \
                    customize(field)\n  field.title = 'Title'\n  \
                    field.setAttribute('alt', 'Alternative')\n  field.setAttribute('alt', '')\n}\n";
        let (found, records) = found(text, &generous());
        assert!(found.declarations.is_empty());
        assert_eq!(
            records,
            [
                (
                    "receiver-evidence-invalidated",
                    at(text, "field.title = 'Title'")
                ),
                (
                    "receiver-evidence-invalidated",
                    at(text, "field.setAttribute('alt', 'Alternative')")
                ),
            ]
        );
    }

    #[test]
    fn a_set_attribute_call_holds_its_evidence_after_its_arguments_run() {
        let text = "import { noIntent } from 'fixture-authoring'\n\
                    export function render(pending) {\n  const field = document.querySelector('#field')\n  \
                    field.setAttribute('title', pending ? 'Title' : noIntent(customize(field), 'Kept'))\n}\n";
        let (found, records) = found(text, &generous());
        // An argument passes the receiver on before the call writes to it.
        assert!(found.declarations.is_empty());
        assert_eq!(
            records,
            [(
                "receiver-evidence-invalidated",
                at(
                    text,
                    "field.setAttribute('title', pending ? 'Title' : noIntent(customize(field), 'Kept'))"
                )
            )]
        );
    }

    #[test]
    fn replacing_set_attribute_or_deleting_a_sink_invalidates_the_receiver() {
        for change in [
            "field.setAttribute = record",
            "field['setAttribute'] = record",
            // A leading `;` keeps the line from continuing the one before.
            ";({ setAttribute: field.setAttribute } = overrides)",
            ";({ setAttribute: field.setAttribute = record } = overrides)",
            ";[field.setAttribute] = overrides",
            ";[field['setAttribute']] = overrides",
            "for (field.setAttribute of overrides) {}",
            "for (field.setAttribute in overrides) {}",
            "field.setAttribute++",
            ";({ prototype: field.__proto__ } = overrides)",
            "delete field.setAttribute",
            "delete field.title",
            "delete field.ariaLabel",
        ] {
            let text = format!(
                "export function render() {{\n  const field = document.querySelector('#field')\n  \
                 {change}\n  field.setAttribute('title', 'Title')\n}}\n"
            );
            let (found, records) = found(&text, &generous());
            assert!(found.declarations.is_empty(), "{change}");
            assert_eq!(
                records,
                [(
                    "receiver-evidence-invalidated",
                    at(&text, "field.setAttribute('title', 'Title')")
                )],
                "{change}"
            );
        }
        // Reading or calling them changes nothing.
        let text =
            "export function render() {\n  const field = document.querySelector('#field')\n  \
                    const set = field.setAttribute\n  field.getAttribute('title')\n  \
                    field.title = 'Title'\n}\n";
        let (found, records) = found(text, &generous());
        assert_eq!(records, []);
        assert_eq!(texts_and_usages(&found), [("Title", "title")]);
    }

    #[test]
    fn a_literal_at_an_attribute_sink_of_no_known_receiver_is_counted() {
        let text = "export function render(field) {\n  field.title = 'Title'\n  \
                    field.setAttribute('alt', 'Alternative')\n  field.title = label\n}\n";
        let (found, records) = found(text, &generous());
        // A property of this name may be no element's, such as a book's
        // `title`, so it is only counted; only an element has
        // `setAttribute()`, so what it sets stops.
        assert_eq!(records, [("receiver-unproven", at(text, "'Alternative'"))]);
        assert!(found.declarations.is_empty());
        assert_eq!(found.outside_profile, 2);
    }

    #[test]
    fn a_function_with_more_origins_than_it_may_track_proves_nothing() {
        let text = "export function render() {\n  const a = document.querySelector('#a')\n  \
                    const b = document.querySelector('#b')\n  a.textContent = 'A'\n}\n";
        let mut limits = generous();
        limits.tracked_origins = 1;
        let (found, records) = found(text, &limits);
        assert!(found.declarations.is_empty());
        assert_eq!(
            records,
            [("tracked-origins", at(text, "a.textContent = 'A'"))]
        );
    }

    #[test]
    fn each_walk_is_prepared_with_only_its_own_origins_as_bits() {
        let text = "const top = document.createElement('p')\nconst again = top\n\
                    export function render() {\n  const pay = document.querySelector('#pay')\n  \
                    const alias = pay\n  pay.textContent = 'Pay'\n  const later = () => [pay, top]\n}\n\
                    top.textContent = 'Top'\n";
        let allocator = Allocator::default();
        let parsed = parse(&allocator, text, Grammar::JsModule);
        let scoping = parsed.semantic.scoping();
        let intrinsics = binding::scan(parsed.program, &bindings(), &mut reporter(text)).unwrap();
        let survey = survey::survey(
            parsed.program,
            text,
            false,
            scoping,
            &intrinsics,
            &Traces::default(),
            &generous(),
        );
        let (roots, crowded) = roots(&survey, &generous());
        assert!(crowded.is_empty());
        assert_eq!(roots.len(), 2);
        let program = (0, text.len() as u32);
        let render = roots
            .keys()
            .copied()
            .find(|scope| *scope != program)
            .unwrap();
        let walk = &roots[&render];
        // One origin, reached through two bindings.
        assert_eq!(walk.width, 1);
        assert_eq!(walk.symbols.len(), 2);
        assert!(walk.symbols.values().all(|&bit| bit == 0));
        // The arrow captures both origins, but only this function's is a
        // bit here.
        assert!(walk.captures.values().all(|bits| bits == &[0]));
        let sink = at(text, "pay.textContent = 'Pay'");
        assert_eq!(
            walk.sinks,
            BTreeMap::from([((sink.0 as u32, sink.1 as u32), 0)])
        );
        // A query finds an element again; only a made one starts over.
        assert!(walk.fresh.is_empty());
        let module = &roots[&program];
        assert_eq!(module.width, 1);
        assert_eq!(module.symbols.len(), 2);
        // Only the binding that runs the call starts over, not its alias.
        assert_eq!(module.fresh.len(), 1);
        assert!(module.fresh.values().all(|&bit| bit == 0));
    }

    #[test]
    fn evidence_follows_the_receiver_and_the_walk() {
        let survey = Survey {
            origins: vec![survey::Origin {
                root: (0, 10),
                fresh: false,
            }],
            dynamic: BTreeSet::from([(20, 30)]),
            ..Survey::default()
        };
        let candidate = |receiver| Candidate {
            assignment: oxc_span::Span::new(1, 5),
            receiver,
            written: oxc_span::Span::new(4, 5),
            value: Value::Dynamic {
                span: oxc_span::Span::new(4, 5),
                inner: oxc_span::Span::new(4, 5),
            },
            compound: false,
            usage: TEXT_CONTENT_USAGE,
        };
        let verdict = |valid, exhausted| Verdict {
            valid: BTreeMap::from([((1, 5), valid)]),
            exhausted,
            steps: 1,
        };
        let proven = |receiver, verdicts: &BTreeMap<Key, Verdict>| {
            evidence(&survey, &candidate(receiver), &BTreeSet::new(), verdicts)
        };
        let tracked = Receiver::Tracked { origin: 0 };
        let walked = BTreeMap::from([((0, 10), verdict(true, false))]);
        assert!(matches!(proven(tracked, &walked), Evidence::Proven));
        let invalid = BTreeMap::from([((0, 10), verdict(false, false))]);
        assert!(matches!(proven(tracked, &invalid), Evidence::Invalidated));
        let exhausted = BTreeMap::from([((0, 10), verdict(true, true))]);
        assert!(matches!(
            proven(tracked, &exhausted),
            Evidence::Limit(JsLimitKind::ProofSteps)
        ));
        assert!(matches!(
            proven(tracked, &BTreeMap::new()),
            Evidence::Invalidated
        ));
        assert!(matches!(
            evidence(
                &survey,
                &candidate(tracked),
                &BTreeSet::from([(0, 10)]),
                &walked
            ),
            Evidence::Limit(JsLimitKind::TrackedOrigins)
        ));
        assert!(matches!(
            proven(Receiver::Direct { root: (0, 10) }, &BTreeMap::new()),
            Evidence::Proven
        ));
        assert!(matches!(
            proven(Receiver::Direct { root: (20, 30) }, &BTreeMap::new()),
            Evidence::Unestablished(Unestablished::DynamicScope)
        ));
        assert!(matches!(
            proven(Receiver::AliasChain, &BTreeMap::new()),
            Evidence::Limit(JsLimitKind::AliasChain)
        ));
    }
}
