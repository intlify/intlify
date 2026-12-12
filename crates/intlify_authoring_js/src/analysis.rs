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
//!
//! A unit that was read hands the declarations it found to
//! `intlify_authoring`, which decides what each message means and whether the
//! use site written with it supplies what it requires. A use of a shared
//! declaration is compared here, with the same comparison, because its
//! declaration may be written anywhere in the unit. A use whose declaration
//! could not be established is not a fact either; the declaration's own
//! diagnostics say why, so the use adds none.

use intlify_authoring::{
    compare_parameters, resolve_declarations_with_cancellation, AuthoringBasis, AuthoringContext,
    AuthoringFailure, DeclarationFacts, DeclarationInput, DeclarationMetadata, Detail, Diagnostic,
    Exclusion, LimitKind, Location, MessageInput, Outcome, ReasonFamily, ReferenceFacts, Region,
    SourceSnapshot, UnitOutcome,
};

use crate::detail;
use crate::dom;
use crate::explicit::{self, Declared, Recognized, Source, Used};
use crate::failure::ProducerFailure;
use crate::limits::{JsAuthoringLimits, JsLimitKind};
use crate::metadata::{self, Annotation};
use crate::parse::{self, Reading};
use crate::profile::JsAuthoringProfile;
use crate::report::Reporter;
use crate::unit::{check_usage_profile, AdmittedUnit};
use crate::workspace::JsAnalysisWorkspace;

/// What analyzing one unit established.
///
/// Nothing in it borrows the workspace. It stays valid after the workspace
/// moves on to another unit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnitAnalysis {
    source: SourceSnapshot,
    outcome: UnitOutcome,
    facts: UnitFacts,
    diagnostics: Box<[Diagnostic]>,
    work: UnitWork,
    outside_profile: u64,
    /// What the unit was read under, so that an inventory is never assembled
    /// from units read under different contexts or profiles.
    basis: AuthoringBasis,
    profile: JsAuthoringProfile,
}

impl UnitAnalysis {
    /// Borrow the analyzed unit's snapshot.
    #[must_use]
    pub const fn source(&self) -> &SourceSnapshot {
        &self.source
    }

    /// Return what happened to the unit.
    #[must_use]
    pub const fn outcome(&self) -> UnitOutcome {
        self.outcome
    }

    /// Return the unit's facts, when every occurrence in it was resolved.
    ///
    /// A blocked or failed unit returns `None` rather than the facts it did
    /// establish, so those cannot be consumed as though the unit had been
    /// covered.
    #[must_use]
    pub fn checked(&self) -> Option<&UnitFacts> {
        matches!(self.outcome, UnitOutcome::Checked).then_some(&self.facts)
    }

    /// Return the independently established facts, whatever the outcome.
    ///
    /// These support inspection only. They are not complete authoring input.
    #[must_use]
    pub const fn inspection_facts(&self) -> &UnitFacts {
        &self.facts
    }

    /// Borrow the diagnostics, in reporting order.
    #[must_use]
    pub fn diagnostics(&self) -> &[Diagnostic] {
        &self.diagnostics
    }

    /// Return the logical work the analysis did.
    #[must_use]
    pub const fn work(&self) -> UnitWork {
        self.work
    }

    /// Return how many literals were assigned to `textContent` of a receiver
    /// with no known DOM origin.
    ///
    /// Such an assignment is outside the profile, so it is neither
    /// recognized nor reported; this count is how coverage can be inspected.
    /// It is counted only when the profile admits a DOM global.
    #[must_use]
    pub const fn outside_profile(&self) -> u64 {
        self.outside_profile
    }

    /// Return whether the unit was read under this context basis and
    /// profile.
    pub(crate) fn read_under(&self, basis: &AuthoringBasis, profile: &JsAuthoringProfile) -> bool {
        self.basis == *basis && self.profile == *profile
    }
}

/// The facts one unit established, each list in canonical occurrence order.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UnitFacts {
    declarations: Box<[DeclarationFacts]>,
    references: Box<[ReferenceFacts]>,
    exclusions: Box<[Exclusion]>,
}

impl UnitFacts {
    /// Borrow the declarations.
    #[must_use]
    pub fn declarations(&self) -> &[DeclarationFacts] {
        &self.declarations
    }

    /// Borrow the references.
    #[must_use]
    pub fn references(&self) -> &[ReferenceFacts] {
        &self.references
    }

    /// Borrow the exclusions.
    #[must_use]
    pub fn exclusions(&self) -> &[Exclusion] {
        &self.exclusions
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
    pub references: u64,
    /// Steps spent proving DOM receiver evidence, every function's together.
    /// Nothing is proven, and so nothing counted, without a DOM global.
    pub proof_steps: u64,
}

/// Analyze one admitted unit.
///
/// The unit is parsed once, under the grammar its snapshot names, and read
/// for the explicit forms the profile registers. The probe is asked around
/// parsing, after the semantic checks, while the tree is walked, and between
/// declarations. How often it is asked is not part of the contract, so it has
/// to be cheap and must not count on a number of calls.
pub fn analyze_unit<C>(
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
    let Classified {
        recognized,
        mut reporter,
        work,
        outside_profile,
    } = match classify(context, profile, unit, limits, workspace, cancelled)? {
        Classification::Failed(analysis) => return Ok(analysis),
        Classification::Read(classified) => classified,
    };
    let (facts, blocked_by_shared) = hand_over(
        context,
        recognized,
        limits,
        workspace.shared(),
        &mut reporter,
        cancelled,
    )?;
    let outcome = if blocked_by_shared || reporter.blocks() {
        UnitOutcome::Blocked
    } else {
        UnitOutcome::Checked
    };
    Ok(UnitAnalysis {
        source: reporter.source().clone(),
        outcome,
        facts,
        diagnostics: reporter.into_diagnostics(),
        work,
        outside_profile,
        basis: context.basis().clone(),
        profile: profile.clone(),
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
    work.references = u64::from(parsed.stats.references);

    // With no intrinsic registered, no syntax is an authoring form, so there
    // is nothing to walk for.
    let bindings = profile.binding_set();
    let mut recognized = if bindings.is_empty() {
        Recognized::default()
    } else {
        explicit::recognize(&parsed, text, bindings, limits, &mut reporter, cancelled)?
    };
    let mut outside_profile = 0;
    if profile.admits_document() {
        let found = dom::recognize(
            &parsed,
            text,
            unit.grammar().is_script(),
            &recognized.intrinsics,
            limits,
            &mut reporter,
            cancelled,
        )?;
        outside_profile = found.outside_profile;
        work.proof_steps = found.proof_steps;
        merge(&mut recognized, found, limits, &reporter)?;
    }
    // An annotation describes what the recognizers declared, so it is read
    // after them. A profile that can declare nothing has nothing to describe.
    if !bindings.is_empty() || profile.admits_document() {
        metadata::attach(
            &parsed,
            text,
            &mut recognized,
            limits,
            &mut reporter,
            cancelled,
        )?;
    }
    // The tree is not needed past this point, and nothing returned borrows it.
    drop(parsed);
    Ok(Classification::Read(Classified {
        recognized,
        reporter,
        work,
        outside_profile,
    }))
}

/// Add what automatic recognition found to the explicit forms.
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
) -> Result<(), ProducerFailure> {
    let offset = recognized.declarations.len();
    recognized.declarations.extend(found.declarations);
    if recognized.declarations.len() as u64 > limits.authoring.declarations {
        return Err(ProducerFailure::Authoring(AuthoringFailure::Limit(
            LimitKind::Declarations,
        )));
    }
    recognized
        .uses
        .extend(found.uses.into_iter().map(|mut used| {
            used.declaration += offset;
            used
        }));
    if recognized.uses.len() as u64 > limits.references {
        return Err(ProducerFailure::Limit(JsLimitKind::References));
    }
    if explicit::overlapping(&recognized.declarations) {
        return Err(ProducerFailure::DeclarationOverlap {
            unit: reporter.source().unit().clone(),
        });
    }
    Ok(())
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
        source: reporter.source().clone(),
        outcome: UnitOutcome::Failed,
        facts: UnitFacts::default(),
        diagnostics: reporter.into_diagnostics(),
        work,
        outside_profile: 0,
        basis,
        profile,
    }))
}

/// Hand the declarations to the shared crate and settle every use.
///
/// Returns the established facts and whether the shared crate blocked any
/// declaration.
fn hand_over<C>(
    context: &dyn AuthoringContext,
    recognized: Recognized,
    limits: &JsAuthoringLimits,
    shared: &mut intlify_authoring::AnalysisWorkspace,
    reporter: &mut Reporter,
    cancelled: &C,
) -> Result<(UnitFacts, bool), ProducerFailure>
where
    C: Fn() -> bool + ?Sized,
{
    if recognized.declarations.is_empty()
        && recognized.uses.is_empty()
        && recognized.exclusions.is_empty()
    {
        return Ok((UnitFacts::default(), false));
    }
    let inputs = declaration_inputs(&recognized.declarations);
    let result = resolve_declarations_with_cancellation(
        context,
        &inputs,
        &limits.authoring,
        shared,
        cancelled,
    )?;
    for diagnostic in result.diagnostics() {
        reporter.push(diagnostic.clone())?;
    }

    // The established facts, found by declaration. Facts come back in
    // canonical order, which is what makes the search valid.
    let established = result.inspection_facts();
    let declarations = &recognized.declarations;
    let facts_of = |index: usize| -> Option<&DeclarationFacts> {
        let occurrence = &declarations[index].occurrence;
        established
            .binary_search_by(|facts| facts.occurrence().canonical_cmp(occurrence))
            .ok()
            .map(|found| &established[found])
            .filter(|facts| facts.occurrence() == occurrence)
    };
    let references = settle_uses(recognized.uses, facts_of, reporter, cancelled)?;

    Ok((
        unit_facts(established, references, recognized.exclusions),
        result.outcome() == Outcome::Blocked,
    ))
}

/// The input the shared crate resolves for each declaration whose annotation
/// was not reported.
fn declaration_inputs(declarations: &[Declared]) -> Vec<DeclarationInput<'_>> {
    declarations
        .iter()
        // A declaration whose annotation was reported is not established:
        // what the author wrote about it is not known.
        .filter(|declared| declared.annotation != Annotation::Rejected)
        .map(|declared| {
            // Both `intent()` sources and `mf2` tags hold MF2, not displayed
            // text, so they reach the same parser as the same kind of input.
            // Displayed text keeps its braces as characters and takes the
            // usage of the sink that displays it.
            let (message, usage) = match declared.source {
                Source::Authored => (MessageInput::Mf2(&declared.text), None),
                Source::Displayed { usage } => (MessageInput::Literal(&declared.text), Some(usage)),
            };
            let metadata = match &declared.annotation {
                Annotation::Valid(values) => DeclarationMetadata {
                    source_locale: values.source_locale.as_deref(),
                    surface_class: values.surface_class.as_deref(),
                    description: values.description.as_deref(),
                },
                Annotation::Absent | Annotation::Rejected => DeclarationMetadata::default(),
            };
            DeclarationInput {
                occurrence: declared.occurrence.clone(),
                message,
                input_map: Some(&declared.input_map),
                metadata,
                usage,
                parameters: declared.parameters.as_deref(),
            }
        })
        .collect()
}

/// The reference facts of the uses whose declaration was established, in
/// canonical order. A use of a shared declaration is kept only when its own
/// parameters match the declaration's.
fn settle_uses<'f, C>(
    uses: Vec<Used>,
    facts_of: impl Fn(usize) -> Option<&'f DeclarationFacts>,
    reporter: &mut Reporter,
    cancelled: &C,
) -> Result<Vec<ReferenceFacts>, ProducerFailure>
where
    C: Fn() -> bool + ?Sized,
{
    let mut references = Vec::new();
    for used in uses {
        if cancelled() {
            return Err(ProducerFailure::Cancelled);
        }
        let Some(target) = facts_of(used.declaration) else {
            continue;
        };
        if used.shared {
            let mut overflow = None;
            let matched = compare_parameters(
                &target.projection().parameters,
                &used.parameters,
                &used.occurrence,
                &mut |record| {
                    if overflow.is_none() {
                        overflow = reporter.push(record).err();
                    }
                },
            );
            if let Some(failure) = overflow {
                return Err(failure);
            }
            if !matched {
                continue;
            }
        }
        references.push(ReferenceFacts::new(
            used.occurrence,
            vec![target.occurrence().clone()],
            used.parameters,
        ));
    }
    references.sort_by(|left, right| left.occurrence().canonical_cmp(right.occurrence()));
    Ok(references)
}

/// A unit's facts, each list in canonical order.
fn unit_facts(
    established: &[DeclarationFacts],
    references: Vec<ReferenceFacts>,
    mut exclusions: Vec<Exclusion>,
) -> UnitFacts {
    exclusions.sort_by(|left, right| left.occurrence().canonical_cmp(right.occurrence()));
    UnitFacts {
        declarations: established.to_vec().into_boxed_slice(),
        references: references.into_boxed_slice(),
        exclusions: exclusions.into_boxed_slice(),
    }
}

#[cfg(test)]
mod tests {
    use intlify_authoring::{AuthoringFailure, LimitKind};

    use super::*;
    use crate::grammar::Grammar;
    use crate::limits::tests::generous;
    use crate::test_support::{admit, at, context, profile, PRELUDE, UNIT};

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
            &|| false,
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
        assert_eq!(work.references, 3);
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
                LimitKind::Diagnostics
            )))
        );
    }
}
