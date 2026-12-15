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

use std::collections::BTreeMap;

use intlify_authoring::{
    compare_elements, compare_parameters, detail, markup_names,
    resolve_declarations_with_cancellation, AuthoringContext, DeclarationFacts, DeclarationInput,
    DeclarationMetadata, Diagnostic, DiagnosticOrigin, Exclusion, MessageInput, Outcome,
    ReasonFamily, ReferenceFacts, ReferenceOutput, Severity, Stage,
};

use super::annotation::Annotation;
use super::candidate::{Declared, Recognized, Source, Used};
use super::failure::ProducerFailure;
use super::record::UnitFacts;
use super::report::Reporter;
use crate::limits::JsAuthoringLimits;

/// Hand the declarations to the shared crate and settle every use.
///
/// Returns the established facts and whether the shared crate blocked any
/// declaration.
pub(crate) fn hand_over<C>(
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

/// The reference facts of the uses whose declarations were all established,
/// in canonical order. A use of shared declarations is kept only when its
/// own parameters match every one of them, and a use that assembles DOM
/// nodes only when its mapping names every markup of each of them, whose
/// open and close markup nest. A declaration with markup that a use formats
/// to text and no use assembles is reported as a warning at the
/// declaration, since its markup is never shown.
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
    // Whether some use formats each declaration to text, and whether some
    // use assembles it, by its index.
    let mut outputs: BTreeMap<usize, (bool, bool)> = BTreeMap::new();
    for used in uses {
        if cancelled() {
            return Err(ProducerFailure::Cancelled);
        }
        let Some(targets) = used
            .declarations
            .iter()
            .map(|declaration| facts_of(*declaration))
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
        for declaration in &used.declarations {
            let output = outputs.entry(*declaration).or_default();
            if used.elements.is_some() {
                output.1 = true;
            } else {
                output.0 = true;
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
    for (declaration, (text, parts)) in outputs {
        let Some(facts) = facts_of(declaration) else {
            continue;
        };
        if text && !parts && !markup_names(&facts.projection().message).is_empty() {
            reporter.push(
                Diagnostic::new(
                    Stage::ContextResolution,
                    DiagnosticOrigin::Authoring(ReasonFamily::AuthoringFormUnsupported),
                    Severity::Warning,
                    facts.occurrence().clone(),
                )
                .with_detail(detail::markup_not_assembled()),
            )?;
        }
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
        );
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
