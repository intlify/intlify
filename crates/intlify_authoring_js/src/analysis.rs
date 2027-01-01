// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! Analyzing one admitted unit.
//!
//! Units are analyzed independently. One call reads one unit, uses only its
//! own workspace, and starts no thread, so a caller can run units in any order
//! or on several workers and get the same results. Putting results in a
//! deterministic order is the caller's merge, not this call's.
//!
//! A unit the author has to fix is a failed unit, not a failed invocation. It
//! carries one diagnostic saying why, and it establishes nothing: a unit that
//! could not be read is not evidence that it contains no declarations.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use intlify_authoring::{
    AuthoringBasis, AuthoringContext, AuthoringFailure, AuthoringLimitKind, ByteRange, Detail,
    Diagnostic, Location, ReasonFamily, Region, SourceSnapshot, UnitOutcome,
};
use oxc_span::Span;

use crate::binding::IntrinsicSymbols;
use crate::detail;
use crate::dom;
use crate::explicit;
use crate::follow::Traces;
use crate::formatted;
use crate::limits::{JsAuthoringLimits, JsLimitKind};
use crate::linked::Linked;
use crate::metadata;
use crate::parse::{self, Reading};
use crate::producer::candidate::{overlapping, Recognized, Target};
use crate::producer::failure::ProducerFailure;
use crate::producer::hand_over::{hand_over, warn_unassembled, HandedOver, Outputs, Settling};
use crate::producer::record::{
    Analyzed, Covered, Keeps, KeptStrings, KeptText, Unasked, UnitFacts, UnitRecord,
};
use crate::producer::report::Reporter;
use crate::producer::unit::{check_usage_profile, AdmittedUnit};
use crate::profile::JsAuthoringProfile;
use crate::span::SpanReporter as _;
use crate::undecided::{self, Strings, Undecided};
use crate::workspace::JsAnalysisWorkspace;

/// What analyzing one unit established.
///
/// Nothing in it borrows the workspace. It stays valid after the workspace
/// moves on to another unit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnitAnalysis {
    pub(crate) record: UnitRecord,
    work: UnitWork,
    outside_profile: u64,
    /// The uses of a declaration another unit exports, which the scope
    /// settles once every unit is read.
    pub(crate) deferred: Vec<Settling>,
    /// How the uses the unit settled itself showed each declaration.
    pub(crate) outputs: Outputs,
    /// The strings nothing decides about, which are warned of once all else
    /// is reported.
    pub(crate) undecided: Undecided,
}

impl UnitAnalysis {
    /// Borrow the analyzed unit's snapshot.
    #[must_use]
    pub const fn source(&self) -> &SourceSnapshot {
        &self.record.source
    }

    /// Return what happened to the unit.
    #[must_use]
    pub const fn outcome(&self) -> UnitOutcome {
        self.record.outcome
    }

    /// Return the unit's facts, when every occurrence in it was resolved.
    ///
    /// A blocked or failed unit returns `None` rather than the facts it did
    /// establish, so those cannot be consumed as though the unit had been
    /// covered.
    #[must_use]
    pub fn checked(&self) -> Option<&UnitFacts> {
        matches!(self.record.outcome, UnitOutcome::Checked).then_some(&self.record.facts)
    }

    /// Return the independently established facts, whatever the outcome.
    ///
    /// These support inspection only. They are not complete authoring input.
    #[must_use]
    pub const fn inspection_facts(&self) -> &UnitFacts {
        &self.record.facts
    }

    /// Borrow the diagnostics, in reporting order.
    #[must_use]
    pub fn diagnostics(&self) -> &[Diagnostic] {
        &self.record.diagnostics
    }

    /// Return the logical work the analysis did.
    #[must_use]
    pub const fn work(&self) -> UnitWork {
        self.work
    }

    /// Return how many literals were written to a sink, `textContent` or
    /// one of the four attribute sinks, of a receiver with no known DOM
    /// origin.
    ///
    /// Such a write is outside the profile, so it is neither
    /// recognized nor reported; this count is how coverage can be inspected.
    /// It is counted only when the profile admits a DOM global.
    #[must_use]
    pub const fn outside_profile(&self) -> u64 {
        self.outside_profile
    }

    /// Borrow what each annotation of the unit keeps as written, in source
    /// order.
    #[must_use]
    pub fn kept(&self) -> &[KeptStrings] {
        &self.record.kept.strings
    }

    /// Borrow the text of each string the unit keeps as written, by an
    /// annotation or in `noIntent()`, in source order.
    #[must_use]
    pub fn kept_texts(&self) -> &[KeptText] {
        &self.record.kept.texts
    }

    /// Borrow where each string of the unit is that nothing decides about and
    /// that is not asked about, as it reads as a name, in source order: none
    /// unless the profile asks about strings.
    #[must_use]
    pub fn unasked(&self) -> &[ByteRange] {
        &self.record.unasked.names
    }

    /// Return where each string is that is read as markup, in source order:
    /// each text in it is asked about, and the string is not.
    #[must_use]
    pub fn unasked_markup(&self) -> &[ByteRange] {
        &self.record.unasked.markup
    }

    /// Return where each text of the unit's markup is that an element marked
    /// `translate="no"` keeps, in source order.
    #[must_use]
    pub fn kept_markup(&self) -> &[ByteRange] {
        &self.record.kept.translate
    }

    /// Warn of the strings nothing decides about, with `room` more records
    /// at most.
    pub(crate) fn warn_undecided(&mut self, room: u64) -> Result<(), ProducerFailure> {
        let undecided = std::mem::take(&mut self.undecided);
        let budget = self.record.diagnostics.len() as u64 + room;
        self.record
            .report(budget, |reporter| undecided.warn(reporter))
    }
}

impl Analyzed for UnitAnalysis {
    fn record(&self) -> &UnitRecord {
        &self.record
    }
}

/// The logical work one analysis did.
///
/// These count what was read, not how long it took, so the same unit gives
/// the same counts on every run and a reused workspace can be compared with a
/// fresh one exactly.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct UnitWork {
    /// Bytes in the unit.
    pub source_bytes: u64,
    /// Times the unit was parsed: once for text, never for a unit that is not.
    pub parse_attempts: u64,
    /// Syntax tree nodes of an accepted unit.
    pub ast_nodes: u64,
    /// Scopes of an accepted unit.
    pub scopes: u64,
    /// Symbols an accepted unit declares.
    pub symbols: u64,
    /// Identifier references in an accepted unit.
    pub identifier_references: u64,
    /// Steps spent proving DOM receiver evidence, every function's together.
    /// Nothing is proven, and so nothing counted, without a DOM global.
    pub proof_steps: u64,
}

/// Analyze one admitted unit.
///
/// The unit is parsed once, under the grammar its snapshot names, and read
/// for the explicit forms the profile registers.
pub fn analyze_unit(
    context: &dyn AuthoringContext,
    profile: &JsAuthoringProfile,
    unit: &AdmittedUnit<'_>,
    limits: &JsAuthoringLimits,
    workspace: &mut JsAnalysisWorkspace,
) -> Result<UnitAnalysis, ProducerFailure> {
    analyze_unit_with_cancellation(context, profile, unit, limits, workspace, &|| false)
}

/// Analyze one admitted unit under a caller-owned cancellation probe.
///
/// The probe is asked around parsing, after the semantic checks, while the
/// tree is walked, and between declarations. How often it is asked is not
/// part of the contract, so it has to be cheap and must not count on a number
/// of calls.
pub fn analyze_unit_with_cancellation<C>(
    context: &dyn AuthoringContext,
    profile: &JsAuthoringProfile,
    unit: &AdmittedUnit<'_>,
    limits: &JsAuthoringLimits,
    workspace: &mut JsAnalysisWorkspace,
    cancelled: &C,
) -> Result<UnitAnalysis, ProducerFailure>
where
    C: Fn() -> bool + ?Sized,
{
    let mut analysis = analyze_linked_unit(
        context,
        profile,
        unit,
        &Linked::default(),
        limits,
        workspace,
        cancelled,
    )?;
    // Alone, the unit's own uses are every use of its declarations.
    let budget = limits.authoring.diagnostics;
    warn_unassembled(
        &mut analysis.record,
        &analysis.outputs,
        &Outputs::new(),
        budget,
    )?;
    let reported = analysis.diagnostics().len() as u64;
    analysis.warn_undecided(budget.saturating_sub(reported))?;
    Ok(analysis)
}

/// Analyze one admitted unit, which is told `linked` of the units it was read
/// with. Its markup that no use assembles and its strings nothing decides
/// about are not warned of yet: they wait for the other units.
pub(crate) fn analyze_linked_unit<C>(
    context: &dyn AuthoringContext,
    profile: &JsAuthoringProfile,
    unit: &AdmittedUnit<'_>,
    linked: &Linked,
    limits: &JsAuthoringLimits,
    workspace: &mut JsAnalysisWorkspace,
    cancelled: &C,
) -> Result<UnitAnalysis, ProducerFailure>
where
    C: Fn() -> bool + ?Sized,
{
    let Classified {
        recognized,
        forms,
        comments,
        shown,
        strings,
        mut reporter,
        work,
        outside_profile,
    } = match classify_linked(context, profile, unit, linked, limits, workspace, cancelled)? {
        Classification::Failed(analysis) => return Ok(analysis),
        Classification::Read(classified) => classified,
    };
    let HandedOver {
        facts,
        blocked,
        deferred,
        outputs,
    } = hand_over(
        context,
        recognized,
        limits,
        workspace.shared(),
        &mut reporter,
        cancelled,
    )?;
    let outcome = if blocked || reporter.blocks() {
        UnitOutcome::Blocked
    } else {
        UnitOutcome::Checked
    };
    Ok(UnitAnalysis {
        record: UnitRecord {
            source: reporter.source().clone(),
            outcome,
            facts,
            forms: forms.into_boxed_slice(),
            comments,
            shown,
            kept: strings.kept,
            unasked: strings.unasked,
            covered: strings.covered,
            diagnostics: reporter.into_diagnostics(),
            put_off: Box::default(),
            basis: context.basis().clone(),
            profile: profile.clone(),
        },
        work,
        outside_profile,
        deferred,
        outputs,
        undecided: strings.undecided,
    })
}

/// What reading one unit's host syntax established.
#[derive(Debug)]
#[allow(
    clippy::large_enum_variant,
    reason = "one value per unit, matched as soon as it is returned"
)]
pub(crate) enum Classification {
    /// The unit could not be read, and its analysis already says why.
    Failed(UnitAnalysis),
    /// The unit was read, and what it declares is classified.
    Read(Classified),
}

/// One read unit's candidates, before any of them reaches `intlify_authoring`.
///
/// Nothing in it borrows the workspace: the tree is released before it is
/// returned.
#[derive(Debug)]
pub(crate) struct Classified {
    pub(crate) recognized: Recognized,
    pub(crate) forms: Vec<ByteRange>,
    pub(crate) comments: Box<[ByteRange]>,
    pub(crate) shown: Box<[ByteRange]>,
    pub(crate) strings: Strings,
    pub(crate) reporter: Reporter,
    pub(crate) work: UnitWork,
    pub(crate) outside_profile: u64,
}

/// Read one admitted unit's host syntax and classify what it declares.
///
/// This is everything [`analyze_unit`] does before it hands declarations to
/// `intlify_authoring`: parsing, the semantic checks, the explicit forms, the
/// proven DOM sinks, and the annotations that describe them. No message is
/// analyzed and no use site is compared yet.
#[cfg(any(test, feature = "benchmark"))]
pub(crate) fn classify<C>(
    context: &dyn AuthoringContext,
    profile: &JsAuthoringProfile,
    unit: &AdmittedUnit<'_>,
    limits: &JsAuthoringLimits,
    workspace: &mut JsAnalysisWorkspace,
    cancelled: &C,
) -> Result<Classification, ProducerFailure>
where
    C: Fn() -> bool + ?Sized,
{
    classify_linked(
        context,
        profile,
        unit,
        &Linked::default(),
        limits,
        workspace,
        cancelled,
    )
}

/// Classify a unit, which is told `linked` of the units it was read with.
pub(crate) fn classify_linked<C>(
    context: &dyn AuthoringContext,
    profile: &JsAuthoringProfile,
    unit: &AdmittedUnit<'_>,
    linked: &Linked,
    limits: &JsAuthoringLimits,
    workspace: &mut JsAnalysisWorkspace,
    cancelled: &C,
) -> Result<Classification, ProducerFailure>
where
    C: Fn() -> bool + ?Sized,
{
    check_usage_profile(context, profile)?;
    let source = unit.snapshot().clone();
    let mut reporter = Reporter::new(source.clone(), limits.authoring.diagnostics);
    let mut work = UnitWork {
        source_bytes: source.byte_length(),
        ..UnitWork::default()
    };
    let Some(text) = unit.text() else {
        // No range can address bytes that are not text, so the record
        // points at the unit as a whole.
        let location = Location::Unit(source.clone());
        let read = (context.basis().clone(), profile.clone());
        return failed(reporter, detail::unit_not_text(), location, work, read);
    };

    work.parse_attempts = 1;
    let parsed = match parse::read(
        workspace.fresh(),
        text,
        unit.grammar(),
        limits,
        source.unit(),
        cancelled,
    )? {
        Reading::Accepted(parsed) => parsed,
        Reading::Rejected(range) => {
            // The range was checked against the text, whose length is the
            // snapshot's, so it always lies inside the unit.
            let location = range
                .and_then(|range| Region::new(source.clone(), range).ok())
                .map_or_else(|| Location::Unit(source.clone()), Location::Region);
            let read = (context.basis().clone(), profile.clone());
            return failed(
                reporter,
                detail::host_syntax_invalid(),
                location,
                work,
                read,
            );
        }
    };
    work.ast_nodes = u64::from(parsed.stats.nodes);
    work.scopes = u64::from(parsed.stats.scopes);
    work.symbols = u64::from(parsed.stats.symbols);
    work.identifier_references = u64::from(parsed.stats.references);

    // With no intrinsic registered, no syntax is an authoring form, so there
    // is nothing to walk for.
    let bindings = profile.binding_set();
    let explicit::Explicit {
        mut recognized,
        intrinsics,
        declaration_reads,
        forms,
    } = if bindings.is_empty() {
        explicit::Explicit {
            recognized: Recognized::default(),
            intrinsics: IntrinsicSymbols::default(),
            declaration_reads: BTreeSet::new(),
            forms: Vec::new(),
        }
    } else {
        explicit::recognize(
            &parsed,
            text,
            bindings,
            linked,
            limits,
            &mut reporter,
            cancelled,
        )?
    };
    let mut outside_profile = 0;
    let mut places = dom::Places::default();
    if profile.admits_document() {
        let traces = linked.traces.as_ref().map_or_else(
            || Cow::Owned(Traces::alone(&parsed, &intrinsics)),
            Cow::Borrowed,
        );
        let found = dom::recognize(
            &parsed,
            text,
            unit.grammar().is_script(),
            &dom::Known {
                intrinsics: &intrinsics,
                traces: &traces,
                declaration_reads: &declaration_reads,
            },
            limits,
            &mut reporter,
            cancelled,
        )?;
        outside_profile = found.outside_profile;
        work.proof_steps = found.proof_steps;
        places = merge(&mut recognized, found, limits, &reporter)?;
    }
    // An annotation describes what the recognizers declared, so it is read
    // after them. A profile that can declare nothing has nothing to describe,
    // unless it asks about strings, which an annotation may keep as written.
    let mut kept = BTreeMap::new();
    if !bindings.is_empty() || profile.admits_document() || profile.asks() {
        kept = metadata::attach(
            &parsed,
            text,
            &mut recognized,
            limits,
            &mut reporter,
            cancelled,
        )?;
    }
    // What is declared, or reported already, needs no asking about, and is
    // not kept. Markup may keep a text, whether the profile asks or not.
    let mut strings = Strings::default();
    if profile.asks()
        || profile.admits_document()
        || !kept.is_empty()
        || !recognized.exclusions.is_empty()
    {
        let declared = recognized.declarations.iter().map(|declared| {
            let range = declared.occurrence.range();
            (range.start(), range.end())
        });
        let mut reported = reporter.ranges();
        // What a value in markup holds is asked about as it is anywhere.
        reported.retain(|range| !places.markup.contains(range));
        let known = undecided::Known {
            profile,
            intrinsics: &intrinsics,
            declared: declared.collect(),
            reported,
            shown: &places.written,
            left: &places.left,
            plain: &places.plain,
            text,
            limits,
            kept,
        };
        strings = undecided::ask(
            &parsed,
            known,
            limits.undecided_strings,
            &reporter,
            cancelled,
        )?;
    }
    // A value the code formats may hold other strings, which are asked about
    // as they are anywhere, so what is said of the value comes after.
    if !bindings.is_empty() {
        formatted::warn(
            &parsed,
            &intrinsics,
            &linked.held,
            &linked.others,
            &mut reporter,
        )?;
    }
    let comments = parsed.program.comments.iter();
    let comments = comments.map(|comment| reporter.range(comment.span));
    let comments = comments.collect::<Result<_, _>>()?;
    // The tree is not needed past this point, and nothing returned borrows it.
    drop(parsed);
    let shown = places.shown.iter();
    let shown = shown.map(|&(start, end)| reporter.range(Span::new(start, end)));
    let shown = shown.collect::<Result<_, _>>()?;
    Ok(Classification::Read(Classified {
        recognized,
        forms,
        comments,
        shown,
        strings,
        reporter,
        work,
        outside_profile,
    }))
}

/// Add what automatic recognition found to the explicit forms, and give the
/// places it read.
///
/// The two recognizers never read the same source: a sink whose value is an
/// explicit form is left to the explicit recognizer. The overlap check runs
/// again over both, so a defect that let them disagree stops the analysis
/// instead of extracting one literal twice.
fn merge(
    recognized: &mut Recognized,
    found: dom::Found,
    limits: &JsAuthoringLimits,
    reporter: &Reporter,
) -> Result<dom::Places, ProducerFailure> {
    let offset = recognized.declarations.len();
    recognized.declarations.extend(found.declarations);
    if recognized.declarations.len() as u64 > limits.authoring.declarations {
        return Err(ProducerFailure::Authoring(AuthoringFailure::Limit(
            AuthoringLimitKind::Declarations,
        )));
    }
    recognized
        .uses
        .extend(found.uses.into_iter().map(|mut used| {
            for declaration in &mut used.declarations {
                if let Target::Local(index) = declaration {
                    *index += offset;
                }
            }
            used
        }));
    if recognized.uses.len() as u64 > limits.references {
        return Err(ProducerFailure::Limit(JsLimitKind::References));
    }
    if overlapping(&recognized.declarations) {
        return Err(ProducerFailure::DeclarationOverlap {
            unit: reporter.source().unit().clone(),
        });
    }
    Ok(found.places)
}

/// Report a unit the author has to fix, establishing nothing.
fn failed(
    mut reporter: Reporter,
    detail: Detail,
    location: Location,
    work: UnitWork,
    (basis, profile): (AuthoringBasis, JsAuthoringProfile),
) -> Result<Classification, ProducerFailure> {
    reporter.at_location(ReasonFamily::AuthoringInputInvalid, detail, location)?;
    Ok(Classification::Failed(UnitAnalysis {
        record: UnitRecord {
            source: reporter.source().clone(),
            outcome: UnitOutcome::Failed,
            facts: UnitFacts::default(),
            forms: Box::default(),
            comments: Box::default(),
            shown: Box::default(),
            kept: Keeps::default(),
            unasked: Unasked::default(),
            covered: Covered::default(),
            diagnostics: reporter.into_diagnostics(),
            put_off: Box::default(),
            basis,
            profile,
        },
        work,
        outside_profile: 0,
        deferred: Vec::new(),
        outputs: Outputs::new(),
        undecided: Undecided::default(),
    }))
}

#[cfg(test)]
mod tests {
    use intlify_authoring::{AuthoringFailure, AuthoringLimitKind, ReferenceOutput};

    use super::*;
    use crate::grammar::Grammar;
    use crate::limits::tests::generous;
    use crate::profile::DomGlobal;
    use crate::test_support::{
        admit, at, context, nodes_profile, profile, NODES_PRELUDE, PRELUDE, UNIT,
    };

    fn analyzed_with(
        profile: &JsAuthoringProfile,
        bytes: &[u8],
        limits: &JsAuthoringLimits,
    ) -> Result<UnitAnalysis, ProducerFailure> {
        let units = admit(&[(UNIT, Grammar::JsModule, bytes)]);
        analyze_unit(
            &context(),
            profile,
            &units[0],
            limits,
            &mut JsAnalysisWorkspace::new(),
        )
    }

    fn analyzed(text: &str) -> UnitAnalysis {
        analyzed_with(&profile(), text.as_bytes(), &generous()).expect("the analysis runs")
    }

    fn details(analysis: &UnitAnalysis) -> Vec<&str> {
        analysis
            .diagnostics()
            .iter()
            .map(|record| {
                record
                    .detail()
                    .map_or(record.origin().code(), Detail::as_str)
            })
            .collect()
    }

    fn range_of(occurrence: &intlify_authoring::Occurrence) -> (u64, u64) {
        (occurrence.range().start(), occurrence.range().end())
    }

    fn classified(text: &[u8]) -> Classification {
        let units = admit(&[(UNIT, Grammar::JsModule, text)]);
        classify(
            &context(),
            &profile(),
            &units[0],
            &generous(),
            &mut JsAnalysisWorkspace::new(),
            &|| false,
        )
        .expect("the unit is read")
    }

    #[test]
    fn classifying_stops_before_any_message_is_analyzed() {
        // The message is malformed MF2. Whether a message is valid is decided
        // when it is handed over, so classifying finds a declaration and no
        // reason to block it, and only the whole analysis blocks the unit.
        let text = format!("{PRELUDE}intent('Hello {{$name')\n");
        let Classification::Read(read) = classified(text.as_bytes()) else {
            panic!("a text unit is read");
        };
        assert_eq!(read.recognized.declarations.len(), 1);
        assert!(!read.reporter.blocks());
        let analysis = analyzed(&text);
        assert_eq!(analysis.outcome(), UnitOutcome::Blocked);
        // Everything counted was counted while classifying.
        assert_eq!(analysis.work(), read.work);
    }

    #[test]
    fn a_unit_that_cannot_be_read_is_already_its_analysis_when_classified() {
        let Classification::Failed(analysis) = classified(&[0xff]) else {
            panic!("bytes that are not text are not read");
        };
        assert_eq!(analysis.outcome(), UnitOutcome::Failed);
        assert_eq!(details(&analysis), ["unit-not-text"]);
    }

    #[test]
    fn a_checked_unit_hands_out_its_facts_through_both_accessors() {
        let text = format!("{PRELUDE}intent('Pay now')\nnoIntent(brand, 'Brand')\n");
        let analysis = analyzed(&text);
        assert_eq!(analysis.outcome(), UnitOutcome::Checked);
        assert_eq!(analysis.source().unit().as_str(), UNIT);
        assert!(analysis.diagnostics().is_empty());
        assert_eq!(analysis.checked(), Some(analysis.inspection_facts()));
        let facts = analysis.inspection_facts();
        assert_eq!(facts.declarations().len(), 1);
        assert_eq!(facts.references().len(), 1);
        assert_eq!(facts.exclusions().len(), 1);

        let work = analysis.work();
        assert_eq!(work.source_bytes, text.len() as u64);
        assert_eq!(work.parse_attempts, 1);
        assert!(work.ast_nodes > 0);
        assert_eq!(work.scopes, 1);
        // The three imports are the only declared names.
        assert_eq!(work.symbols, 3);
        assert_eq!(work.identifier_references, 3);
    }

    #[test]
    fn the_nodes_of_a_message_are_no_text_to_put_in_markup() {
        let profile = nodes_profile().with_dom_globals([DomGlobal::Document]);
        for (statement, expected) in [
            (
                "view.innerHTML = `<p>${intentNodes('Read', {})}</p>`",
                &["markup-value"][..],
            ),
            (
                "view.innerHTML = `<p>${ok ? intentNodes('Read', {}) : intent('Open')}</p>`",
                &["markup-value"],
            ),
            ("view.replaceChildren(intentNodes('Read', {}))", &[]),
        ] {
            let text = format!(
                "{NODES_PRELUDE}export function show(ok) {{\n  const view = document.querySelector('p')\n  {statement}\n}}\n"
            );
            let analysis =
                analyzed_with(&profile, text.as_bytes(), &generous()).expect("the analysis runs");
            assert_eq!(details(&analysis), expected, "{statement}");
        }
    }

    #[test]
    fn a_blocked_unit_keeps_its_facts_for_inspection_only() {
        let analysis = analyzed(&format!("{PRELUDE}intent('Pay now')\nintent(computed())\n"));
        assert_eq!(analysis.outcome(), UnitOutcome::Blocked);
        assert_eq!(details(&analysis), ["message-dynamic"]);
        assert_eq!(analysis.checked(), None);
        let facts = analysis.inspection_facts();
        assert_eq!(facts.declarations().len(), 1);
        assert_eq!(facts.references().len(), 1);
    }

    #[test]
    fn a_unit_that_is_not_text_fails_at_the_unit_as_a_whole_without_parsing() {
        let analysis =
            analyzed_with(&profile(), &[0x66, 0xff], &generous()).expect("the analysis runs");
        assert_eq!(analysis.outcome(), UnitOutcome::Failed);
        assert_eq!(details(&analysis), ["unit-not-text"]);
        assert!(matches!(
            analysis.diagnostics()[0].location(),
            Location::Unit(_)
        ));
        assert_eq!(analysis.inspection_facts(), &UnitFacts::default());
        assert_eq!(
            analysis.work(),
            UnitWork {
                source_bytes: 2,
                ..UnitWork::default()
            }
        );
    }

    #[test]
    fn a_unit_the_host_rejects_fails_where_the_host_says() {
        let text = "const = 1\n";
        let analysis = analyzed(text);
        assert_eq!(analysis.outcome(), UnitOutcome::Failed);
        assert_eq!(details(&analysis), ["host-syntax-invalid"]);
        let Location::Region(region) = analysis.diagnostics()[0].location() else {
            panic!("the rejection points into the unit");
        };
        assert_eq!(
            (region.range().start(), region.range().end()),
            at(text, "=")
        );
        assert_eq!(analysis.work().parse_attempts, 1);
        assert_eq!(analysis.work().ast_nodes, 0);
    }

    #[test]
    fn a_profile_that_registers_nothing_reads_no_form_but_still_reads_the_unit() {
        // With nothing it could declare, an annotation has nothing to
        // describe, so neither a misplaced nor a misspelled one is read.
        let text = format!(
            "{PRELUDE}intent('Pay now')\nregister(intent)\n/* @intlify {{}} */\n// @intlify\n"
        );
        let analysis = analyzed_with(&JsAuthoringProfile::new(), text.as_bytes(), &generous())
            .expect("the analysis runs");
        assert_eq!(analysis.outcome(), UnitOutcome::Checked);
        assert!(analysis.diagnostics().is_empty());
        assert_eq!(analysis.checked(), Some(&UnitFacts::default()));
        assert!(analysis.work().ast_nodes > 0);
    }

    #[test]
    fn facts_come_in_canonical_order_whatever_order_they_were_found_in() {
        // The shared use is settled after the walk and the inline one during
        // it, so they are found in the opposite of source order.
        let text =
            format!("{PRELUDE}const greeting = mf2`Hi`\nintent(greeting)\nintent('Pay now')\n");
        let analysis = analyzed(&text);
        assert_eq!(analysis.outcome(), UnitOutcome::Checked);
        let facts = analysis.inspection_facts();
        let declarations: Vec<_> = facts
            .declarations()
            .iter()
            .map(|facts| range_of(facts.occurrence()))
            .collect();
        assert_eq!(declarations, [at(&text, "mf2`Hi`"), at(&text, "'Pay now'")]);
        let references: Vec<_> = facts
            .references()
            .iter()
            .map(|reference| {
                (
                    range_of(reference.occurrence()),
                    range_of(&reference.declarations()[0]),
                )
            })
            .collect();
        assert_eq!(
            references,
            [
                (at(&text, "intent(greeting)"), at(&text, "mf2`Hi`")),
                (at(&text, "intent('Pay now')"), at(&text, "'Pay now'")),
            ]
        );
    }

    #[test]
    fn a_use_whose_declaration_is_blocked_is_no_fact_and_adds_no_record() {
        let text = format!(
            "{PRELUDE}const broken = mf2`Hello {{$name`\nintent(broken, {{ name }})\n\
             intent('Bye {{$name', {{ name }})\n"
        );
        let analysis = analyzed(&text);
        assert_eq!(analysis.outcome(), UnitOutcome::Blocked);
        // One record per broken message, from the shared crate, and nothing
        // about the uses: the declarations already say why.
        assert_eq!(analysis.diagnostics().len(), 2);
        assert!(analysis
            .diagnostics()
            .iter()
            .all(|record| record.stage() == intlify_authoring::Stage::MessageAnalysis));
        assert_eq!(analysis.inspection_facts(), &UnitFacts::default());
    }

    #[test]
    fn a_shared_uses_records_count_against_the_same_bound_as_every_other() {
        let text = format!("{PRELUDE}const greeting = mf2`Hello {{$name}}!`\nintent(greeting)\n");
        let mut limits = generous();
        limits.authoring.diagnostics = 1;
        let analysis = analyzed_with(&profile(), text.as_bytes(), &limits).unwrap();
        assert_eq!(analysis.outcome(), UnitOutcome::Blocked);
        assert_eq!(details(&analysis), ["parameter-missing"]);
        // The use's comparison reports into this unit's bounded collector;
        // with no room left the analysis stops rather than drop the record.
        limits.authoring.diagnostics = 0;
        assert_eq!(
            analyzed_with(&profile(), text.as_bytes(), &limits),
            Err(ProducerFailure::Authoring(AuthoringFailure::Limit(
                AuthoringLimitKind::Diagnostics
            )))
        );
    }

    /// The analysis of a unit that may assemble DOM nodes, `text` after its
    /// imports.
    fn assembled(text: &str) -> UnitAnalysis {
        let text = [NODES_PRELUDE, text].concat();
        analyzed_with(&nodes_profile(), text.as_bytes(), &generous()).expect("the analysis runs")
    }

    #[test]
    fn an_assembling_use_takes_the_four_message_forms_and_records_parts() {
        for text in [
            "intentNodes('Read {#link}docs{/link}', { link })\n",
            "intentNodes(mf2`Read {#link}docs{/link}`, { link })\n",
            "const help = mf2`Read {#link}docs{/link}`\nintentNodes(help, { link })\n",
            "const a = mf2`Read {#link}docs{/link}`\nconst b = mf2`See {#link}help{/link}`\nintentNodes(flag ? a : b, { link })\n",
        ] {
            let analysis = assembled(text);
            assert_eq!(details(&analysis), Vec::<&str>::new(), "{text}");
            let references = analysis.inspection_facts().references();
            assert_eq!(references.len(), 1, "{text}");
            assert_eq!(references[0].output(), ReferenceOutput::Parts, "{text}");
        }
        let analysis = assembled("intent('Save')\n");
        assert_eq!(
            analysis.inspection_facts().references()[0].output(),
            ReferenceOutput::Text
        );
    }

    #[test]
    fn the_mapping_names_every_markup_of_every_message_the_use_may_show() {
        let analysis = assembled(
            "const a = mf2`{#link}docs{/link}`\nconst b = mf2`{#b}help{/b}`\nintentNodes(flag ? a : b, { link })\n",
        );
        assert_eq!(details(&analysis), ["markup-element-missing"]);
        assert_eq!(analysis.diagnostics()[0].parameter(), Some("b"));
        assert_eq!(analysis.outcome(), UnitOutcome::Blocked);
        // The use is not established.
        assert!(analysis.inspection_facts().references().is_empty());
        // The mapping may name markup the message does not use.
        let analysis = assembled("intentNodes('{#link}docs{/link}', { link, strong })\n");
        assert_eq!(details(&analysis), Vec::<&str>::new());
    }

    #[test]
    fn an_assembled_message_nests_its_markup_as_elements_do() {
        let analysis = assembled("intentNodes('{#a}x{#b}y{/a}z{/b}', { a, b })\n");
        assert_eq!(details(&analysis), ["markup-unnested"]);
        assert_eq!(analysis.outcome(), UnitOutcome::Blocked);
        assert!(analysis.inspection_facts().references().is_empty());
    }

    #[test]
    fn a_message_with_markup_that_no_use_assembles_is_warned_of() {
        let analysis = assembled("const help = mf2`Read {#link}docs{/link}`\nintent(help)\n");
        assert_eq!(details(&analysis), ["markup-not-assembled"]);
        assert_ne!(analysis.outcome(), UnitOutcome::Blocked);
        // Text needs no nesting, and the warning is all it gets.
        let analysis = assembled("intent('{#a}x{/b}')\n");
        assert_eq!(details(&analysis), ["markup-not-assembled"]);
        // Once a use assembles the message, a text use is intended.
        let analysis = assembled(
            "const help = mf2`Read {#link}docs{/link}`\nintent(help)\nintentNodes(help, { link })\n",
        );
        assert_eq!(details(&analysis), Vec::<&str>::new());
    }

    #[test]
    fn each_message_with_markup_a_text_use_may_show_is_warned_of() {
        // A choice may show either message, so the second is warned of as
        // the first would be.
        let analysis = assembled(
            "const a = mf2`plain`\nconst b = mf2`{#link}docs{/link}`\nintent(flag ? a : b)\n",
        );
        assert_eq!(details(&analysis), ["markup-not-assembled"]);
        // Two such messages are two warnings, each of a form, not of a
        // mismatch.
        let analysis =
            assembled("const a = mf2`{#b}x{/b}`\nconst c = mf2`{#i}y{/i}`\nintent(a)\nintent(c)\n");
        assert_eq!(
            details(&analysis),
            ["markup-not-assembled", "markup-not-assembled"]
        );
        for record in analysis.diagnostics() {
            assert_eq!(record.origin().code(), "authoring-form-unsupported");
            assert_eq!(record.severity(), intlify_authoring::Severity::Warning);
        }
    }

    #[test]
    fn the_records_of_markup_count_against_the_same_bound_as_every_other() {
        let bounded = |text: &str, diagnostics: u64| {
            let mut limits = generous();
            limits.authoring.diagnostics = diagnostics;
            let text = [NODES_PRELUDE, text].concat();
            analyzed_with(&nodes_profile(), text.as_bytes(), &limits)
        };
        // A mapping that cannot be read, and a warning of markup no use
        // assembles: with no room left the analysis stops rather than drop
        // either.
        for (text, detail) in [
            ("intentNodes('{#a}x{/a}', elements)\n", "elements-opaque"),
            ("intent('{#a}x{/a}')\n", "markup-not-assembled"),
        ] {
            assert_eq!(details(&bounded(text, 1).unwrap()), [detail], "{text}");
            assert_eq!(
                bounded(text, 0),
                Err(ProducerFailure::Authoring(AuthoringFailure::Limit(
                    AuthoringLimitKind::Diagnostics
                ))),
                "{text}"
            );
        }
    }

    #[test]
    fn the_strings_a_unit_is_asked_about_leave_records_to_all_else() {
        // The mismatch and the markup are found after the strings are.
        let text = format!(
            "{NODES_PRELUDE}export const WORDS = ['A', 'B', 'C']\n\
             intent('Hi', {{ extra: 1 }})\nintent('{{#x}}y{{/x}}')\n"
        );
        let bounded = |diagnostics: u64| {
            let mut limits = generous();
            limits.authoring.diagnostics = diagnostics;
            let profile = nodes_profile().with_text_check(true);
            analyzed_with(&profile, text.as_bytes(), &limits)
        };
        for (diagnostics, strings) in [
            (5, &["text-undecided"; 3][..]),
            (4, &["text-undecided", "text-undecided-rest"]),
            (3, &["text-undecided-rest"]),
        ] {
            let analysis = bounded(diagnostics).expect("each has a record");
            let expected = [strings, &["parameter-extra", "markup-not-assembled"]].concat();
            let mut found = details(&analysis);
            found.sort_by_key(|detail| expected.iter().position(|other| other == detail));
            assert_eq!(found, expected, "{diagnostics}");
        }
        assert_eq!(
            bounded(2),
            Err(ProducerFailure::Authoring(AuthoringFailure::Limit(
                AuthoringLimitKind::Diagnostics
            )))
        );
    }

    #[test]
    fn the_mapping_is_read_as_a_parameter_object_is() {
        for (text, detail) in [
            ("intentNodes('{#a}x{/a}', elements)\n", "elements-opaque"),
            (
                "intentNodes('{#a}x{/a}', { ...elements })\n",
                "element-spread",
            ),
            ("intentNodes('{#a}x{/a}', { a() {} })\n", "element-accessor"),
            ("intentNodes('{#a}x{/a}', { [name]: a })\n", "element-key"),
            (
                "intentNodes('{#a}x{/a}', { __proto__: a })\n",
                "element-prototype",
            ),
            ("intentNodes('{#a}x{/a}')\n", "intent-nodes-arguments"),
            (
                "intentNodes('{#a}x{/a}', { a }, {}, extra)\n",
                "intent-nodes-arguments",
            ),
        ] {
            assert_eq!(details(&assembled(text)), [detail], "{text}");
        }
        // A parameter object comes third.
        let analysis = assembled("intentNodes('{#a}{$name}{/a}', { a }, { name })\n");
        assert_eq!(details(&analysis), Vec::<&str>::new());
    }

    /// The range of each record of `analysis`, in `text` after the imports.
    fn record_ranges(analysis: &UnitAnalysis) -> Vec<(u64, u64)> {
        analysis
            .diagnostics()
            .iter()
            .map(|record| {
                let range = record.location().range().expect("a range");
                (range.start(), range.end())
            })
            .collect()
    }

    #[test]
    fn a_mapping_a_const_of_the_unit_holds_is_read_wherever_it_is_declared() {
        for text in [
            "const elements = { link }\nintentNodes('{#link}docs{/link}', elements)\n",
            "function render() { intentNodes('{#link}docs{/link}', elements) }\nconst elements = { link }\n",
            "function render() {\n  const elements = { link }\n  intentNodes('{#link}docs{/link}', elements)\n}\n",
            "const shared = { link }\nconst elements = shared\nintentNodes('{#link}docs{/link}', elements)\n",
        ] {
            let analysis = assembled(text);
            assert_eq!(details(&analysis), Vec::<&str>::new(), "{text}");
            let references = analysis.inspection_facts().references();
            assert_eq!(references.len(), 1, "{text}");
            assert_eq!(references[0].output(), ReferenceOutput::Parts, "{text}");
        }
    }

    #[test]
    fn uses_share_a_const_mapping_which_is_read_once() {
        let analysis = assembled(
            "const a = mf2`{#link}docs{/link}`\nconst b = mf2`{#strong}soon{/strong}`\nconst elements = { link, strong }\nintentNodes(a, elements)\nintentNodes(b, elements)\n",
        );
        assert_eq!(details(&analysis), Vec::<&str>::new());
        assert_eq!(analysis.inspection_facts().references().len(), 2);
        // An object that cannot be read is reported once, whichever uses
        // name it, and serves none of them.
        let analysis = assembled(
            "const elements = { ...more }\nintentNodes('{#a}x{/a}', elements)\nintentNodes('{#a}y{/a}', elements)\n",
        );
        assert_eq!(details(&analysis), ["element-spread"]);
        assert!(analysis.inspection_facts().references().is_empty());
        assert_eq!(analysis.outcome(), UnitOutcome::Blocked);
    }

    #[test]
    fn a_write_of_a_property_of_a_const_mapping_stops_every_use_of_it() {
        let text = "const elements = { link }\nelements.link = other\nintentNodes('{#link}docs{/link}', elements)\nintentNodes('{#link}help{/link}', elements)\n";
        let analysis = assembled(text);
        assert_eq!(details(&analysis), ["elements-written"]);
        assert_eq!(
            record_ranges(&analysis),
            [at(&[NODES_PRELUDE, text].concat(), "elements.link")]
        );
        assert!(analysis.inspection_facts().references().is_empty());
        assert_eq!(analysis.outcome(), UnitOutcome::Blocked);
        // A const object no use takes as its mapping may be written.
        let analysis = assembled(
            "const other = { link }\nother.link = more\nintentNodes('{#link}docs{/link}', { link })\n",
        );
        assert_eq!(details(&analysis), Vec::<&str>::new());
    }

    #[test]
    fn a_const_mapping_names_every_markup_as_one_at_the_call_does() {
        let analysis = assembled("const elements = { link }\nintentNodes('{#b}x{/b}', elements)\n");
        assert_eq!(details(&analysis), ["markup-element-missing"]);
        assert!(analysis.inspection_facts().references().is_empty());
    }

    #[test]
    fn a_mapping_no_const_object_holds_cannot_be_read() {
        for text in [
            "let elements = { link }\nintentNodes('{#link}docs{/link}', elements)\n",
            "import { elements } from './elements'\nintentNodes('{#link}docs{/link}', elements)\n",
            "const elements = make()\nintentNodes('{#link}docs{/link}', elements)\n",
        ] {
            let analysis = assembled(text);
            assert_eq!(details(&analysis), ["elements-opaque"], "{text}");
            assert_eq!(
                record_ranges(&analysis),
                [at(&[NODES_PRELUDE, text].concat(), "elements)")]
                    .map(|(start, end)| (start, end - 1)),
                "{text}"
            );
        }
    }

    #[test]
    fn a_wrong_number_of_arguments_is_reported_where_it_is_written() {
        // An extra argument is reported where it is written, and missing
        // ones at the call.
        for (text, needle) in [
            ("intentNodes('{#a}x{/a}', { a }, {}, extra)\n", "extra"),
            ("intentNodes('{#a}x{/a}')\n", "intentNodes('{#a}x{/a}')"),
        ] {
            let analysis = assembled(text);
            assert_eq!(details(&analysis), ["intent-nodes-arguments"], "{text}");
            let range = analysis.diagnostics()[0]
                .location()
                .range()
                .expect("a range");
            assert_eq!(
                (range.start(), range.end()),
                at(&[NODES_PRELUDE, text].concat(), needle),
                "{text}"
            );
        }
    }

    #[test]
    fn an_assembling_use_cannot_be_excluded() {
        let analysis = assembled("noIntent(intentNodes('{#a}x{/a}', { a }), 'not text')\n");
        assert_eq!(details(&analysis), ["explicit-forms-nested"]);
    }

    #[test]
    fn an_assembling_use_assigned_to_a_sink_is_not_the_sinks_text() {
        // Its value is nodes, which a type checker refuses at a text sink;
        // the sink leaves the use to the explicit form.
        for text in [
            "const box = document.querySelector('#box')\nbox.textContent = intentNodes('{#a}x{/a}', { a })\n",
            "const box = document.querySelector('#box')\nbox.textContent = flag ? intentNodes('{#a}x{/a}', { a }) : ''\n",
        ] {
            let text = [NODES_PRELUDE, text].concat();
            let profile = nodes_profile().with_dom_globals([crate::profile::DomGlobal::Document]);
            let analysis = analyzed_with(&profile, text.as_bytes(), &generous()).unwrap();
            assert_eq!(details(&analysis), Vec::<&str>::new(), "{text}");
            let references = analysis.inspection_facts().references();
            assert_eq!(references.len(), 1, "{text}");
            assert_eq!(references[0].output(), ReferenceOutput::Parts, "{text}");
        }
    }
}
