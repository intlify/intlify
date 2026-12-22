// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! Handing one unit's declarations to `intlify_authoring` and settling its
//! uses.
//!
//! A unit that was read hands the declarations it found to
//! `intlify_authoring`, which decides what each message means and whether the
//! use site written with it supplies what it requires. A use of a shared
//! declaration is compared here, with the same comparison, because its
//! declaration may be written anywhere in the unit. A use whose declaration
//! could not be established is not a fact either; the declaration's own
//! diagnostics say why, so the use adds none.
//!
//! A use of a declaration another unit exports is settled the same way, but
//! only once every unit of the scope is read, since that unit's facts are
//! not known while this one is: the unit hands it back unsettled, with the
//! way its own uses showed each declaration, for the scope to settle.

use std::collections::BTreeMap;

use intlify_authoring::{
    compare_elements, compare_parameters, detail, markup_names,
    resolve_declarations_with_cancellation, AuthoringContext, DeclarationFacts, DeclarationInput,
    DeclarationMetadata, Diagnostic, DiagnosticOrigin, Exclusion, MessageInput, Occurrence,
    Outcome, ParameterBinding, ReasonFamily, ReferenceFacts, ReferenceOutput, Severity, Stage,
};

use super::annotation::Annotation;
use super::candidate::{Declared, Recognized, Source, Target};
use super::failure::ProducerFailure;
use super::record::{UnitFacts, UnitRecord};
use super::report::Reporter;
use crate::limits::JsAuthoringLimits;

/// How the uses that settled showed one declaration: as text, assembled into
/// DOM nodes, or both.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Shown {
    pub(crate) text: bool,
    pub(crate) parts: bool,
}

/// How the uses that settled showed each declaration, by its occurrence.
pub(crate) type Outputs = BTreeMap<Occurrence, Shown>;

/// A use to settle against the declarations it may use, named by their
/// occurrences.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Settling {
    pub(crate) occurrence: Occurrence,
    pub(crate) targets: Vec<Occurrence>,
    /// Whether the declarations are shared, so the use site's parameters are
    /// compared on their own rather than as the declaration's.
    pub(crate) shared: bool,
    pub(crate) parameters: Vec<ParameterBinding>,
    /// The names of the mapping a use that assembles gives, or `None` for a
    /// use that formats to text.
    pub(crate) elements: Option<Vec<String>>,
}

/// What handing one unit over established.
#[derive(Debug, Default)]
pub(crate) struct HandedOver {
    pub(crate) facts: UnitFacts,
    /// Whether the shared crate blocked any declaration.
    pub(crate) blocked: bool,
    /// The uses of a declaration another unit exports, still to settle.
    pub(crate) deferred: Vec<Settling>,
    /// How the uses that settled showed each declaration.
    pub(crate) outputs: Outputs,
}

/// Hand the declarations to the shared crate and settle every use that
/// names only declarations of the unit.
pub(crate) fn hand_over<C>(
    context: &dyn AuthoringContext,
    recognized: Recognized,
    limits: &JsAuthoringLimits,
    shared: &mut intlify_authoring::AnalysisWorkspace,
    reporter: &mut Reporter,
    cancelled: &C,
) -> Result<HandedOver, ProducerFailure>
where
    C: Fn() -> bool + ?Sized,
{
    if recognized.declarations.is_empty()
        && recognized.uses.is_empty()
        && recognized.exclusions.is_empty()
    {
        return Ok(HandedOver::default());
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
    let facts_of = |occurrence: &Occurrence| established_facts(established, occurrence);
    let declarations = &recognized.declarations;
    let mut local = Vec::new();
    let mut deferred = Vec::new();
    for used in recognized.uses {
        let imported = used
            .declarations
            .iter()
            .any(|target| matches!(target, Target::Imported(_)));
        // A declaration the use reaches both in the unit and through an
        // import of it, as a cycle of re-exports allows, is one target.
        let mut targets: Vec<Occurrence> = Vec::new();
        for target in used.declarations {
            let occurrence = match target {
                Target::Local(index) => declarations[index].occurrence.clone(),
                Target::Imported(occurrence) => occurrence,
            };
            if !targets.contains(&occurrence) {
                targets.push(occurrence);
            }
        }
        let settling = Settling {
            occurrence: used.occurrence,
            targets,
            shared: used.shared,
            parameters: used.parameters,
            elements: used.elements,
        };
        if imported {
            deferred.push(settling);
        } else {
            local.push(settling);
        }
    }
    // Markup is warned of once every use of the declaration is known,
    // which a use of another unit may assemble.
    let (references, outputs) = settle_uses(local, facts_of, reporter, cancelled)?;

    Ok(HandedOver {
        facts: unit_facts(established, references, recognized.exclusions),
        blocked: result.outcome() == Outcome::Blocked,
        deferred,
        outputs,
    })
}

/// The facts `established` holds for the declaration at `occurrence`, if
/// it was established. `established` is in canonical order.
pub(crate) fn established_facts<'f>(
    established: &'f [DeclarationFacts],
    occurrence: &Occurrence,
) -> Option<&'f DeclarationFacts> {
    established
        .binary_search_by(|facts| facts.occurrence().canonical_cmp(occurrence))
        .ok()
        .map(|found| &established[found])
        .filter(|facts| facts.occurrence() == occurrence)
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

/// The reference facts of the uses whose declarations were all established,
/// in canonical order, and how they showed each declaration. A use of
/// shared declarations is kept only when its own parameters match every one
/// of them, and a use that assembles DOM nodes only when its mapping names
/// every markup of each of them, whose open and close markup nest.
pub(crate) fn settle_uses<'f, C>(
    uses: Vec<Settling>,
    facts_of: impl Fn(&Occurrence) -> Option<&'f DeclarationFacts>,
    reporter: &mut Reporter,
    cancelled: &C,
) -> Result<(Vec<ReferenceFacts>, Outputs), ProducerFailure>
where
    C: Fn() -> bool + ?Sized,
{
    let mut references = Vec::new();
    let mut outputs = Outputs::new();
    for used in uses {
        if cancelled() {
            return Err(ProducerFailure::Cancelled);
        }
        let Some(targets) = used
            .targets
            .iter()
            .map(&facts_of)
            .collect::<Option<Vec<_>>>()
        else {
            continue;
        };
        let mut overflow = None;
        let mut matched = true;
        let mut report = |record| {
            if overflow.is_none() {
                overflow = reporter.push(record).err();
            }
        };
        if used.shared {
            for target in &targets {
                matched &= compare_parameters(
                    &target.projection().parameters,
                    &used.parameters,
                    &used.occurrence,
                    &mut report,
                );
            }
        }
        if let Some(elements) = &used.elements {
            for target in &targets {
                matched &= compare_elements(
                    &target.projection().message,
                    elements,
                    &used.occurrence,
                    &mut report,
                );
            }
        }
        if let Some(failure) = overflow {
            return Err(failure);
        }
        if !matched {
            continue;
        }
        for target in &used.targets {
            let shown = outputs.entry(target.clone()).or_default();
            if used.elements.is_some() {
                shown.parts = true;
            } else {
                shown.text = true;
            }
        }
        let output = if used.elements.is_some() {
            ReferenceOutput::Parts
        } else {
            ReferenceOutput::Text
        };
        references.push(
            ReferenceFacts::new(
                used.occurrence,
                targets
                    .iter()
                    .map(|target| target.occurrence().clone())
                    .collect(),
                used.parameters,
            )
            .with_output(output),
        );
    }
    references.sort_by(|left, right| left.occurrence().canonical_cmp(right.occurrence()));
    Ok((references, outputs))
}

/// Warn, in `record`, at each of its declarations with markup that a use
/// shows as text and none assembles, since its markup is never shown: the
/// uses of its own unit show each as `own` says, and those of other units
/// as `across` says. The warnings count against the unit's `budget` of
/// diagnostics.
pub(crate) fn warn_unassembled(
    record: &mut UnitRecord,
    own: &Outputs,
    across: &Outputs,
    budget: u64,
) -> Result<(), ProducerFailure> {
    let warnings: Vec<Diagnostic> = record
        .facts
        .declarations()
        .iter()
        .filter_map(|facts| {
            let occurrence = facts.occurrence();
            let own = own.get(occurrence).copied().unwrap_or_default();
            let other = across.get(occurrence).copied().unwrap_or_default();
            let shown = Shown {
                text: own.text || other.text,
                parts: own.parts || other.parts,
            };
            unassembled(shown, facts).then(|| unassembled_warning(occurrence))
        })
        .collect();
    if warnings.is_empty() {
        return Ok(());
    }
    let diagnostics = std::mem::take(&mut record.diagnostics).into_vec();
    let mut reporter = Reporter::resume(record.source.clone(), budget, diagnostics);
    for warning in warnings {
        reporter.push(warning)?;
    }
    record.diagnostics = reporter.into_diagnostics();
    Ok(())
}

/// Whether a declaration shown as `shown` has markup that no use assembles
/// although a use shows it as text.
pub(crate) fn unassembled(shown: Shown, facts: &DeclarationFacts) -> bool {
    shown.text && !shown.parts && !markup_names(&facts.projection().message).is_empty()
}

/// The warning that the markup of the declaration at `occurrence` is never
/// shown.
pub(crate) fn unassembled_warning(occurrence: &Occurrence) -> Diagnostic {
    Diagnostic::new(
        Stage::ContextResolution,
        DiagnosticOrigin::Authoring(ReasonFamily::AuthoringFormUnsupported),
        Severity::Warning,
        occurrence.clone(),
    )
    .with_detail(detail::markup_not_assembled())
}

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
    use intlify_authoring::{AnalysisWorkspace, ByteRange, Occurrence, OccurrenceRole};

    use super::*;
    use crate::analysis::{classify, Classification, Classified};
    use crate::grammar::Grammar;
    use crate::limits::tests::generous;
    use crate::producer::annotation::Values;
    use crate::test_support::{admit, context, profile, snapshot, PRELUDE, UNIT};
    use crate::workspace::JsAnalysisWorkspace;

    fn declared(source: Source, annotation: Annotation) -> Declared {
        Declared {
            occurrence: Occurrence::new(
                snapshot(UNIT, Grammar::JsModule, b"0123456789"),
                ByteRange::new(0, 4).unwrap(),
                OccurrenceRole::IntentLiteral,
            )
            .unwrap(),
            source,
            text: "Pay".to_owned(),
            input_map: Vec::new(),
            parameters: None,
            annotation,
        }
    }

    /// Read `text` and hand what it declares over, returning the result and
    /// how many records the unit holds afterwards.
    fn handed(text: &str) -> (Result<(UnitFacts, bool), ProducerFailure>, usize) {
        let units = admit(&[(UNIT, Grammar::JsModule, text.as_bytes())]);
        let Classification::Read(Classified {
            recognized,
            mut reporter,
            ..
        }) = classify(
            &context(),
            &profile(),
            &units[0],
            &generous(),
            &mut JsAnalysisWorkspace::new(),
            &|| false,
        )
        .expect("the unit is read")
        else {
            panic!("a text unit is read");
        };
        let result = hand_over(
            &context(),
            recognized,
            &generous(),
            &mut AnalysisWorkspace::new(),
            &mut reporter,
            &|| false,
        )
        .map(|handed| (handed.facts, handed.blocked));
        (result, reporter.into_diagnostics().len())
    }

    #[test]
    fn authored_text_is_mf2_and_takes_no_usage() {
        let declarations = [declared(Source::Authored, Annotation::Absent)];
        let [input] = &declaration_inputs(&declarations)[..] else {
            panic!("one input");
        };
        assert_eq!(input.message, MessageInput::Mf2("Pay"));
        assert_eq!(input.usage, None);
        assert_eq!(input.metadata, DeclarationMetadata::default());
        assert_eq!(input.parameters, None);
    }

    #[test]
    fn displayed_text_is_literal_and_takes_its_own_usage() {
        let source = Source::Displayed {
            usage: "fixture-usage",
        };
        let declarations = [declared(source, Annotation::Absent)];
        let [input] = &declaration_inputs(&declarations)[..] else {
            panic!("one input");
        };
        assert_eq!(input.message, MessageInput::Literal("Pay"));
        assert_eq!(input.usage, Some("fixture-usage"));
    }

    #[test]
    fn a_valid_annotation_supplies_the_metadata() {
        let values = Values {
            source_locale: Some("en".to_owned()),
            surface_class: Some("button".to_owned()),
            description: Some("Pays the order".to_owned()),
            no_intent: None,
        };
        let declarations = [declared(Source::Authored, Annotation::Valid(values))];
        let [input] = &declaration_inputs(&declarations)[..] else {
            panic!("one input");
        };
        assert_eq!(
            input.metadata,
            DeclarationMetadata {
                source_locale: Some("en"),
                surface_class: Some("button"),
                description: Some("Pays the order"),
            }
        );
    }

    #[test]
    fn a_declaration_whose_annotation_was_reported_is_left_out() {
        let declarations = [
            declared(Source::Authored, Annotation::Rejected),
            declared(Source::Displayed { usage: "kept" }, Annotation::Absent),
        ];
        let [input] = &declaration_inputs(&declarations)[..] else {
            panic!("one input");
        };
        assert_eq!(input.usage, Some("kept"));
    }

    #[test]
    fn a_unit_with_nothing_recognized_hands_nothing_over() {
        assert_eq!(
            handed("const total = 1\n"),
            (Ok((UnitFacts::default(), false)), 0)
        );
    }

    #[test]
    fn a_message_the_shared_crate_blocks_is_no_fact() {
        let (result, records) = handed(&format!("{PRELUDE}intent('Hello {{$name')\n"));
        let (facts, blocked) = result.expect("the hand-over runs");
        assert!(blocked);
        assert_eq!(facts, UnitFacts::default());
        assert_eq!(records, 1);
    }

    #[test]
    fn a_shared_use_that_supplies_what_its_message_requires_is_a_reference() {
        let text = format!(
            "{PRELUDE}const greeting = mf2`Hello {{$name}}!`\nintent(greeting, {{ name }})\n"
        );
        let (result, records) = handed(&text);
        let (facts, blocked) = result.expect("the hand-over runs");
        assert!(!blocked);
        assert_eq!(records, 0);
        let [declaration] = facts.declarations() else {
            panic!("one declaration");
        };
        let [reference] = facts.references() else {
            panic!("one reference");
        };
        assert_eq!(reference.declarations(), [declaration.occurrence().clone()]);
    }

    #[test]
    fn a_conditional_use_refers_to_every_alternative() {
        let text = format!(
            "{PRELUDE}const loading = mf2`Loading {{$name}}`\nconst done = mf2`Done {{$name}}`\n\
             intent(pending ? loading : done, {{ name }})\n"
        );
        let (result, records) = handed(&text);
        let (facts, blocked) = result.expect("the hand-over runs");
        assert!(!blocked);
        assert_eq!(records, 0);
        let [reference] = facts.references() else {
            panic!("one reference");
        };
        let declared: Vec<_> = facts
            .declarations()
            .iter()
            .map(|declaration| declaration.occurrence().clone())
            .collect();
        assert_eq!(reference.declarations(), &declared[..]);
    }

    #[test]
    fn a_conditional_use_whose_parameters_do_not_fit_an_alternative_is_no_reference() {
        // Whichever alternative it does not fit, first or last.
        for choice in ["pending ? loading : done", "pending ? done : loading"] {
            let text = format!(
                "{PRELUDE}const loading = mf2`Loading {{$name}}`\nconst done = mf2`Done`\n\
                 intent({choice}, {{ name }})\n"
            );
            let (result, records) = handed(&text);
            let (facts, blocked) = result.expect("the hand-over runs");
            // Both messages are sound; the use fits only one of them.
            assert!(!blocked, "{choice}");
            assert_eq!(facts.declarations().len(), 2, "{choice}");
            assert!(facts.references().is_empty(), "{choice}");
            assert_eq!(records, 1, "{choice}");
        }
    }

    #[test]
    fn a_conditional_use_of_a_declaration_that_is_not_established_is_no_reference() {
        let text = format!(
            "{PRELUDE}const broken = mf2`Broken {{$`\nconst done = mf2`Done`\n\
             intent(pending ? broken : done)\n"
        );
        let (result, records) = handed(&text);
        let (facts, blocked) = result.expect("the hand-over runs");
        // The broken message blocks itself; the use of it and of a sound one
        // refers to neither, and adds nothing to what the message reports.
        assert!(blocked);
        assert_eq!(facts.declarations().len(), 1);
        assert!(facts.references().is_empty());
        let (_, alone) = handed(&format!("{PRELUDE}const broken = mf2`Broken {{$`\n"));
        assert_eq!(records, alone);
    }

    #[test]
    fn a_shared_use_that_supplies_too_little_is_reported_and_no_reference() {
        let text = format!("{PRELUDE}const greeting = mf2`Hello {{$name}}!`\nintent(greeting)\n");
        let (result, records) = handed(&text);
        let (facts, blocked) = result.expect("the hand-over runs");
        // The message itself is sound; only this use of it is not.
        assert!(!blocked);
        assert_eq!(facts.declarations().len(), 1);
        assert!(facts.references().is_empty());
        assert_eq!(records, 1);
    }
}
