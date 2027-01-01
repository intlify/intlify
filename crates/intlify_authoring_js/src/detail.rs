// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! The details this crate reports.
//!
//! As in `intlify_authoring`, a detail names which cause inside a reason
//! family one record reports, so that a fixture asserts the cause it means
//! rather than any cause sharing the family. Details are not a stable public
//! code registry; nothing outside this workspace should branch on one.

use intlify_authoring::Detail;

use crate::limits::JsLimitKind;

/// The unit's bytes are exactly what its snapshot names, and are not UTF-8.
#[must_use]
pub fn unit_not_text() -> Detail {
    Detail::literal("unit-not-text")
}

/// The host rejected the unit under the grammar its snapshot names.
#[must_use]
pub fn host_syntax_invalid() -> Detail {
    Detail::literal("host-syntax-invalid")
}

/// An intrinsic is referenced other than as the callee of a direct call, or
/// for `mf2`, as the tag of a template.
///
/// Assigning it, passing it, calling it optionally or through `.call`,
/// constructing it, and exporting it all use a known intrinsic in a way this
/// profile does not read, so each is reported rather than treated as an
/// ordinary value.
#[must_use]
pub fn intrinsic_use_unsupported() -> Detail {
    Detail::literal("intrinsic-use-unsupported")
}

/// A registered module is imported other than by a direct named import.
#[must_use]
pub fn import_form_unsupported() -> Detail {
    Detail::literal("import-form-unsupported")
}

/// `intentNodes()` has no source or no mapping, a spread argument, or more
/// than three arguments.
#[must_use]
pub fn intent_nodes_arguments() -> Detail {
    Detail::literal("intent-nodes-arguments")
}

/// The mapping of an `intentNodes()` call is neither an object literal nor
/// a binding a `const` declaration of the unit initializes with one, nor an
/// import of one another unit exports, directly or through `const`
/// declarations that only rename it.
#[must_use]
pub fn elements_opaque() -> Detail {
    Detail::literal("elements-opaque")
}

/// Code in the unit writes a property of an object an `intentNodes()` call
/// of any unit takes as its mapping from a `const` declaration, through a
/// binding that holds it or an import of it, by assignment, `delete`, or an
/// update.
#[must_use]
pub fn elements_written() -> Detail {
    Detail::literal("elements-written")
}

/// Code in the unit writes a property of a `const` object literal that holds
/// values traced to explicit authoring, which a sink takes as localized, by
/// assignment, `delete`, or an update.
#[must_use]
pub fn table_written() -> Detail {
    Detail::literal("table-written")
}

/// Code in the unit puts such an object literal itself, not a copy of it, in
/// another object, by assignment or with `Object.assign()`: a write through
/// that object would change what a sink takes, and is not found.
#[must_use]
pub fn table_stored() -> Detail {
    Detail::literal("table-stored")
}

/// The mapping of an `intentNodes()` call spreads another object.
#[must_use]
pub fn element_spread() -> Detail {
    Detail::literal("element-spread")
}

/// The mapping of an `intentNodes()` call has an accessor or a method.
#[must_use]
pub fn element_accessor() -> Detail {
    Detail::literal("element-accessor")
}

/// The mapping of an `intentNodes()` call has a name that is not static.
#[must_use]
pub fn element_key() -> Detail {
    Detail::literal("element-key")
}

/// The mapping of an `intentNodes()` call sets its prototype with
/// `__proto__:`.
#[must_use]
pub fn element_prototype() -> Detail {
    Detail::literal("element-prototype")
}

/// `intent()` has no source, a spread argument, or more than two arguments.
#[must_use]
pub fn intent_arguments() -> Detail {
    Detail::literal("intent-arguments")
}

/// `intent()` chooses with a condition or a logical expression among
/// something other than `mf2` declarations, of the unit or imported from
/// another. The condition is not evaluated, and no alternative is chosen.
#[must_use]
pub fn conditional_selection() -> Detail {
    Detail::literal("conditional-selection")
}

/// `intent()` names an imported binding that names no `mf2` declaration the
/// caller resolved: one imported from a module that is not one of the
/// units, or that the caller did not resolve, or a name that unit does not
/// export as a declaration.
#[must_use]
pub fn module_reference() -> Detail {
    Detail::literal("module-reference")
}

/// `intent()` names a binding that aliases a declaration instead of naming
/// the declaration itself.
#[must_use]
pub fn declaration_alias() -> Detail {
    Detail::literal("declaration-alias")
}

/// An `mf2` declaration, of the unit or imported from another, is read as a
/// value: neither as the message of `intent()` or `intentNodes()`, nor in an
/// export. A declaration gives no text of its own; a use formats it.
#[must_use]
pub fn declaration_read() -> Detail {
    Detail::literal("declaration-read")
}

/// `intent()` and `noIntent()` are nested in each other, so one position is
/// both localized and excluded.
#[must_use]
pub fn explicit_forms_nested() -> Detail {
    Detail::literal("explicit-forms-nested")
}

/// A message source is a template with substitutions.
#[must_use]
pub fn template_substitution() -> Detail {
    Detail::literal("template-substitution")
}

/// A message source is computed at run time.
#[must_use]
pub fn message_dynamic() -> Detail {
    Detail::literal("message-dynamic")
}

/// A parameter argument is not an object literal.
#[must_use]
pub fn parameters_opaque() -> Detail {
    Detail::literal("parameters-opaque")
}

/// A parameter object spreads another object.
#[must_use]
pub fn parameter_spread() -> Detail {
    Detail::literal("parameter-spread")
}

/// A parameter's key is computed, or is not an identifier or a string.
#[must_use]
pub fn parameter_key() -> Detail {
    Detail::literal("parameter-key")
}

/// A parameter is a getter, a setter, or a method.
#[must_use]
pub fn parameter_accessor() -> Detail {
    Detail::literal("parameter-accessor")
}

/// A parameter object sets its own prototype with `__proto__: value`.
#[must_use]
pub fn parameter_prototype() -> Detail {
    Detail::literal("parameter-prototype")
}

/// `noIntent()` has a spread argument or more than two arguments.
#[must_use]
pub fn exclusion_arguments() -> Detail {
    Detail::literal("exclusion-arguments")
}

/// `noIntent()` gives no reason.
#[must_use]
pub fn exclusion_reason_missing() -> Detail {
    Detail::literal("exclusion-reason-missing")
}

/// `noIntent()` gives a reason computed at run time.
#[must_use]
pub fn exclusion_reason_dynamic() -> Detail {
    Detail::literal("exclusion-reason-dynamic")
}

/// `noIntent()` gives a reason that is empty or whitespace alone.
#[must_use]
pub fn exclusion_reason_empty() -> Detail {
    Detail::literal("exclusion-reason-empty")
}

/// A literal spells a surrogate the profile does not accept.
#[must_use]
pub fn surrogate_escape() -> Detail {
    Detail::literal("surrogate-escape")
}

/// A tagged template keeps an escape that has no cooked value.
#[must_use]
pub fn template_escape_invalid() -> Detail {
    Detail::literal("template-escape-invalid")
}

/// A literal assigned to a receiver whose evidence some path invalidated.
///
/// The receiver starts at an admitted origin and is followed, but a call,
/// a store or another exposure on at least one path to the assignment may
/// have changed what its display property does.
#[must_use]
pub fn receiver_evidence_invalidated() -> Detail {
    Detail::literal("receiver-evidence-invalidated")
}

/// A literal assigned to a receiver reached through a binding the tracer
/// does not follow: `let`, `var`, a script's top level, or an alias made in
/// another function.
#[must_use]
pub fn receiver_binding_unsupported() -> Detail {
    Detail::literal("receiver-binding-unsupported")
}

/// A literal assigned, in another function, to a receiver followed in the
/// function that made it.
#[must_use]
pub fn receiver_captured() -> Detail {
    Detail::literal("receiver-captured")
}

/// A literal assigned to a receiver whose origin call does not take exactly
/// one static string.
#[must_use]
pub fn origin_argument_unsupported() -> Detail {
    Detail::literal("origin-argument-unsupported")
}

/// A literal assigned to a receiver whose origin is in a function a `with`
/// statement or a sloppy direct `eval` makes dynamically scoped.
#[must_use]
pub fn origin_scope_dynamic() -> Detail {
    Detail::literal("origin-scope-dynamic")
}

/// A text sink, `textContent` or `innerText`, assigned a value computed at
/// run time, which cannot be one message.
#[must_use]
pub fn sink_value_dynamic() -> Detail {
    Detail::literal("sink-value-dynamic")
}

/// An attribute sink assigned a value computed at run time, which cannot be
/// one message.
#[must_use]
pub fn attribute_value_dynamic() -> Detail {
    Detail::literal("attribute-value-dynamic")
}

/// A sink updated with a compound operator, which builds its text from
/// pieces.
#[must_use]
pub fn sink_compound_assignment() -> Detail {
    Detail::literal("sink-compound-assignment")
}

/// An `mf2` tag written where text is shown, which declares a message but is
/// not one to display.
#[must_use]
pub fn sink_descriptor() -> Detail {
    Detail::literal("sink-descriptor")
}

/// A literal written to a sink of a receiver with no known origin, which
/// cannot be localized there: to `textContent` or `innerText` of any such
/// receiver, to an attribute sink of one found through the document, or
/// set with `setAttribute()`.
#[must_use]
pub fn receiver_unproven() -> Detail {
    Detail::literal("receiver-unproven")
}

/// A value shown through a DOM API the profile localizes nothing at, which
/// cannot be localized there: the text an element is replaced with
/// (`outerText`), a text node or an insertion (`document.createTextNode()`,
/// `new Text()`, `insertAdjacentText()`, and `append()` and its kin when the
/// argument is a text as it is spelled), the document's title, an `aria-`
/// attribute a reader is told other than `aria-label`, an attribute sink set
/// through an optional call, a dialog (`alert()`, `confirm()`, `prompt()`), or
/// markup (`innerHTML`, `outerHTML`, `insertAdjacentHTML()`,
/// `document.write()`) none of which is written there.
#[must_use]
pub fn text_unfollowed() -> Detail {
    Detail::literal("text-unfollowed")
}

/// A text written in markup where that is shown: the text of an element, or
/// an attribute a reader is told, that is not localized.
#[must_use]
pub fn markup_text() -> Detail {
    Detail::literal("markup-text")
}

/// A value put in markup where that is shown, which nothing says is
/// localized, or is no text: the first one of the markup.
#[must_use]
pub fn markup_value() -> Detail {
    Detail::literal("markup-value")
}

/// The details of a text, or a value, that is shown as it is written. A unit
/// that one blocks holds all that its author declared, and every use of it.
const SHOWN_AS_WRITTEN: [fn() -> Detail; 12] = [
    attribute_value_dynamic,
    markup_text,
    markup_value,
    origin_argument_unsupported,
    origin_scope_dynamic,
    receiver_binding_unsupported,
    receiver_captured,
    receiver_evidence_invalidated,
    receiver_unproven,
    sink_compound_assignment,
    sink_value_dynamic,
    text_unfollowed,
];

/// Whether a unit that `detail` blocks holds all that its author declared, and
/// every use of it, so that it may be taken as it is.
pub(crate) fn leaves_nothing_out(detail: Detail) -> bool {
    SHOWN_AS_WRITTEN.iter().any(|shown| shown() == detail)
}

/// A text written in markup, where the markup is not known to be shown, or
/// `noIntent()` holds it.
#[must_use]
pub fn markup_text_undecided() -> Detail {
    Detail::literal("markup-text-undecided")
}

/// A string literal or a template nothing decides about: no message, not
/// kept as written, not markup, and not where a string is never text a reader
/// sees.
#[must_use]
pub fn text_undecided() -> Detail {
    Detail::literal("text-undecided")
}

/// The strings nothing decides about beyond those a unit is asked about one
/// by one, from the first of them to the last.
#[must_use]
pub fn text_undecided_rest() -> Detail {
    Detail::literal("text-undecided-rest")
}

/// A value a use gives a message is a string the code formats, such as what
/// `toLocaleDateString()` gives.
#[must_use]
pub fn value_preformatted() -> Detail {
    Detail::literal("value-preformatted")
}

/// A host bound on one literal or one use site was exhausted.
///
/// The shared crate names its own bounds in the record's limit. A host bound
/// has no place there, so the detail names it, spelled as the bound is.
#[must_use]
pub fn limit(kind: JsLimitKind) -> Detail {
    Detail::literal(kind.as_str())
}

/// A literal uses a legacy octal escape, or `\8` or `\9`.
#[must_use]
pub fn legacy_escape() -> Detail {
    Detail::literal("legacy-escape")
}

/// A comment names `@intlify` but is not a block comment that starts with
/// it: a line comment or a documentation comment.
///
/// It is reported rather than ignored, so an author whose metadata would
/// otherwise be silently lost learns that it is not read.
#[must_use]
pub fn metadata_comment_form() -> Detail {
    Detail::literal("metadata-comment-form")
}

/// What follows `@intlify` is not exactly one JSON value.
///
/// This covers a syntax error, text after the value, and an escape that
/// does not decode to Unicode scalar values.
#[must_use]
pub fn metadata_json_malformed() -> Detail {
    Detail::literal("metadata-json-malformed")
}

/// The annotation's JSON value is not an object.
#[must_use]
pub fn metadata_not_object() -> Detail {
    Detail::literal("metadata-not-object")
}

/// The annotation names one member twice.
#[must_use]
pub fn metadata_member_duplicate() -> Detail {
    Detail::literal("metadata-member-duplicate")
}

/// The annotation has a member other than `sourceLocale`, `surfaceClass`
/// and `description`, such as a misspelled one.
#[must_use]
pub fn metadata_member_unknown() -> Detail {
    Detail::literal("metadata-member-unknown")
}

/// An annotation member's value is not a string.
#[must_use]
pub fn metadata_value_not_string() -> Detail {
    Detail::literal("metadata-value-not-string")
}

/// An annotation member's value is empty or whitespace alone.
#[must_use]
pub fn metadata_value_empty() -> Detail {
    Detail::literal("metadata-value-empty")
}

/// An annotation is not directly before a statement of a statement list:
/// it is inside an expression, after the last statement, or before a
/// statement that is not in a list.
#[must_use]
pub fn metadata_misplaced() -> Detail {
    Detail::literal("metadata-misplaced")
}

/// More than one annotation comes before the same statement. None of them
/// applies; they are neither merged nor chosen between.
#[must_use]
pub fn metadata_repeated() -> Detail {
    Detail::literal("metadata-repeated")
}

/// The statement after an annotation declares no message of its own.
///
/// A declaration inside a nested function, class or block is not one, since
/// an annotation never applies to a whole function or block.
#[must_use]
pub fn metadata_target_absent() -> Detail {
    Detail::literal("metadata-target-absent")
}

/// The statement after an annotation declares more than one message, so
/// which one it describes is not known.
#[must_use]
pub fn metadata_target_ambiguous() -> Detail {
    Detail::literal("metadata-target-ambiguous")
}

/// The statement after an annotation that keeps its strings as written shows
/// text of its own, which is localized where it is shown.
#[must_use]
pub fn metadata_keeps_message() -> Detail {
    Detail::literal("metadata-keeps-message")
}

/// The statement after an annotation that keeps its strings as written has
/// none of its own.
#[must_use]
pub fn metadata_keeps_nothing() -> Detail {
    Detail::literal("metadata-keeps-nothing")
}

/// The statement after an annotation only uses a shared declaration, whose
/// metadata a use cannot redefine.
#[must_use]
pub fn metadata_target_reference() -> Detail {
    Detail::literal("metadata-target-reference")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_detail_is_spelled_exactly_and_names_one_cause() {
        let details = [
            (unit_not_text(), "unit-not-text"),
            (host_syntax_invalid(), "host-syntax-invalid"),
            (intrinsic_use_unsupported(), "intrinsic-use-unsupported"),
            (import_form_unsupported(), "import-form-unsupported"),
            (intent_arguments(), "intent-arguments"),
            (intent_nodes_arguments(), "intent-nodes-arguments"),
            (elements_opaque(), "elements-opaque"),
            (elements_written(), "elements-written"),
            (table_written(), "table-written"),
            (table_stored(), "table-stored"),
            (element_spread(), "element-spread"),
            (element_accessor(), "element-accessor"),
            (element_key(), "element-key"),
            (element_prototype(), "element-prototype"),
            (conditional_selection(), "conditional-selection"),
            (module_reference(), "module-reference"),
            (declaration_alias(), "declaration-alias"),
            (declaration_read(), "declaration-read"),
            (explicit_forms_nested(), "explicit-forms-nested"),
            (template_substitution(), "template-substitution"),
            (message_dynamic(), "message-dynamic"),
            (parameters_opaque(), "parameters-opaque"),
            (parameter_spread(), "parameter-spread"),
            (parameter_key(), "parameter-key"),
            (parameter_accessor(), "parameter-accessor"),
            (parameter_prototype(), "parameter-prototype"),
            (exclusion_arguments(), "exclusion-arguments"),
            (exclusion_reason_missing(), "exclusion-reason-missing"),
            (exclusion_reason_dynamic(), "exclusion-reason-dynamic"),
            (exclusion_reason_empty(), "exclusion-reason-empty"),
            (surrogate_escape(), "surrogate-escape"),
            (template_escape_invalid(), "template-escape-invalid"),
            (legacy_escape(), "legacy-escape"),
            (
                receiver_evidence_invalidated(),
                "receiver-evidence-invalidated",
            ),
            (
                receiver_binding_unsupported(),
                "receiver-binding-unsupported",
            ),
            (receiver_captured(), "receiver-captured"),
            (origin_argument_unsupported(), "origin-argument-unsupported"),
            (origin_scope_dynamic(), "origin-scope-dynamic"),
            (sink_value_dynamic(), "sink-value-dynamic"),
            (attribute_value_dynamic(), "attribute-value-dynamic"),
            (sink_compound_assignment(), "sink-compound-assignment"),
            (sink_descriptor(), "sink-descriptor"),
            (receiver_unproven(), "receiver-unproven"),
            (text_unfollowed(), "text-unfollowed"),
            (markup_text(), "markup-text"),
            (markup_value(), "markup-value"),
            (markup_text_undecided(), "markup-text-undecided"),
            (text_undecided(), "text-undecided"),
            (text_undecided_rest(), "text-undecided-rest"),
            (value_preformatted(), "value-preformatted"),
            (limit(JsLimitKind::InputSegments), "input-segments"),
            (limit(JsLimitKind::AliasChain), "alias-chain"),
            (limit(JsLimitKind::TrackedOrigins), "tracked-origins"),
            (limit(JsLimitKind::ProofSteps), "proof-steps"),
            (limit(JsLimitKind::ParameterBindings), "parameter-bindings"),
            (limit(JsLimitKind::AnnotationBytes), "annotation-bytes"),
            (metadata_comment_form(), "metadata-comment-form"),
            (metadata_json_malformed(), "metadata-json-malformed"),
            (metadata_not_object(), "metadata-not-object"),
            (metadata_member_duplicate(), "metadata-member-duplicate"),
            (metadata_member_unknown(), "metadata-member-unknown"),
            (metadata_value_not_string(), "metadata-value-not-string"),
            (metadata_value_empty(), "metadata-value-empty"),
            (metadata_misplaced(), "metadata-misplaced"),
            (metadata_repeated(), "metadata-repeated"),
            (metadata_target_absent(), "metadata-target-absent"),
            (metadata_target_ambiguous(), "metadata-target-ambiguous"),
            (metadata_target_reference(), "metadata-target-reference"),
            (metadata_keeps_message(), "metadata-keeps-message"),
            (metadata_keeps_nothing(), "metadata-keeps-nothing"),
        ];
        for (detail, spelling) in details {
            assert_eq!(detail.as_str(), spelling);
            assert!(
                crate::explanation::of_detail(detail).is_some(),
                "{spelling} has no explanation"
            );
        }
        // A fixture tells causes apart by their detail, so no two may share
        // one.
        let mut spellings: Vec<&str> = details.iter().map(|(detail, _)| detail.as_str()).collect();
        spellings.sort_unstable();
        spellings.dedup();
        assert_eq!(spellings.len(), details.len());
    }
}
