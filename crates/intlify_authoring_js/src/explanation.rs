// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! What each detail this producer reports means, and what to do about it,
//! for the reader of a report: one sentence for what happened and one for
//! what to do, as the shared crate gives its own details.

use intlify_authoring::explanation::Explanation;
use intlify_authoring::Detail;

const fn explained(code: &'static str, meaning: &'static str, fix: &'static str) -> Explanation {
    Explanation { code, meaning, fix }
}

/// What to do when a bound on one function is exhausted.
const SPLIT: &str = "Split the function into smaller ones.";

/// What to do when a bound on one file is exhausted.
const SPLIT_FILE: &str = "Split the file into smaller ones.";

/// What to do about a file that is too large.
const TOO_LARGE: &str = "Split a file so large, or keep the data in it that no reader sees in a JSON file, which the analysis does not read.";

/// What to do about a text written in markup.
const IN_MARKUP: &str = "Write it in its place with `intent()` from `intlify`, in a template, such as `<h1>${intent('Drafts')}</h1>` or `<button title=\"${intent('Close')}\">`. Make what is read together one message, with each value a parameter, such as `intent('You have {$count} items', { count })`, escaped as the code escapes it now, such as `{ name: escapeHtml(name) }`. Where a part of the text has an element of its own, such as a link, leave the element around the text empty, write each tag in the message, such as `{#link}Read more{/link}`, and put in what `intentNodes()` from `intlify/dom` returns with `replaceChildren()`. Keep text that must not be translated with `noIntent(text, reason)` in its place, or mark its element `translate=\"no\"`.";

/// Every detail this producer defines, the bounds of [`crate::JsLimitKind`]
/// included.
pub const DETAILS: [Explanation; 76] = [
    explained(
        "unit-not-text",
        "The file is not UTF-8 text.",
        "Save the file as UTF-8.",
    ),
    explained(
        "host-syntax-invalid",
        "The file is not valid JavaScript or TypeScript.",
        "Fix the syntax error: `tsc` says where it is in a TypeScript file, and `node --check` in a JavaScript one.",
    ),
    explained(
        "intrinsic-use-unsupported",
        "`intent`, `mf2`, `intentNodes` or `noIntent` is used other than in a direct call, or for `mf2` as a template tag.",
        "Call it directly, such as `intent('Save')`; do not assign, pass, export or call it optionally.",
    ),
    explained(
        "import-form-unsupported",
        "An Intlify entry is imported other than by a named import.",
        "Import the names directly, such as `import { intent, mf2 } from 'intlify'`.",
    ),
    explained(
        "intent-nodes-arguments",
        "`intentNodes()` has no message or no mapping, a spread argument, or more than three arguments.",
        "Call it as `intentNodes(message, mapping)` or `intentNodes(message, mapping, parameters)`.",
    ),
    explained(
        "elements-opaque",
        "The mapping of `intentNodes()` is not an object literal, or a `const` or an import that holds one.",
        "Write the mapping as an object literal where it is passed, such as `{ link: () => anchor }`, or as a `const` that is one; a function that returns one is not followed.",
    ),
    explained(
        "elements-written",
        "Code changes a property of an object that `intentNodes()` takes as its mapping.",
        "Leave the mapping as it is declared; make another object for other elements.",
    ),
    explained(
        "table-written",
        "Code changes a property of a `const` object whose values are text written with `intent()` or `noIntent()`.",
        "Leave the object as it is declared; make another object for other text.",
    ),
    explained(
        "table-stored",
        "Code puts a `const` object whose values are text written with `intent()` or `noIntent()`, or an object in it, in another object, where its text could be changed unseen.",
        "Put a text of it there, such as `labels.title`, or `String(labels[key])` where a key chooses one, or a whole copy, such as `structuredClone(labels)`. `{ ...labels }` shares the objects in it.",
    ),
    explained(
        "element-spread",
        "The mapping of `intentNodes()` spreads another object.",
        "Name each element in the mapping itself.",
    ),
    explained(
        "element-accessor",
        "The mapping of `intentNodes()` has a getter, a setter or a method.",
        "Give each element as a property whose value is a function, such as `link: () => anchor`.",
    ),
    explained(
        "element-key",
        "The mapping of `intentNodes()` has a computed name.",
        "Write each name as it is, such as `link`.",
    ),
    explained(
        "element-prototype",
        "The mapping of `intentNodes()` sets its prototype with `__proto__`.",
        "Remove `__proto__` from the mapping.",
    ),
    explained(
        "intent-arguments",
        "`intent()` has no message, a spread argument, or more than two arguments.",
        "Call it as `intent(message)` or `intent(message, parameters)`.",
    ),
    explained(
        "conditional-selection",
        "`intent()` chooses with a condition among something other than names of `mf2` declarations.",
        "Write the condition around `intent()`, such as `done ? intent('Saved') : intent('Saving…')`, or declare each message with `mf2` in a `const` of its own and choose among those, such as `intent(done ? saved : saving)`.",
    ),
    explained(
        "module-reference",
        "`intent()` names an import that is not an `mf2` declaration of a source file Intlify follows.",
        "Declare the message with `mf2` in the file under `src` that exports it, and import it from there by a relative path.",
    ),
    explained(
        "declaration-alias",
        "`intent()` names a binding that only renames an `mf2` declaration.",
        "Pass the declaration by the name it is declared or imported with.",
    ),
    explained(
        "declaration-read",
        "An `mf2` declaration is read as a value, but a declaration has no text until a use formats it.",
        "Pass the declaration to `intent()` or `intentNodes()`, and use what they return, such as `show(intent(saved))`.",
    ),
    explained(
        "explicit-forms-nested",
        "`intent()` and `noIntent()` are nested, so one text is both translated and kept as written.",
        "Use only one of them for the text.",
    ),
    explained(
        "template-substitution",
        "The message is a template literal with substitutions, so its text is not known before run time.",
        "Write each value as a placeholder and pass it as a parameter, such as `intent('Hello, {$name}!', { name })`.",
    ),
    explained(
        "message-dynamic",
        "The message is computed at run time, so it cannot be translated.",
        "Write the message as a literal, or declare it with `mf2` in a `const` and name that. A text a caller gives is a message already when the caller writes it with `intent()`: use it as it is. To choose by a key, return each from a function, such as `case 'idle': return intent('Idle')` and `default: return noIntent('', 'No title')`, and write what it returns, such as `document.title = titleOf(state)`. One of a table, such as `{ idle: intent('Idle'), busy: intent('Working…') }`, goes into an element with `replaceChildren(labels[state])`.",
    ),
    explained(
        "parameters-opaque",
        "The parameters of the call are not an object literal.",
        "Write them as an object literal, such as `{ name: user.name }`.",
    ),
    explained(
        "parameter-spread",
        "The parameters spread another object.",
        "Name each parameter in the object itself.",
    ),
    explained(
        "parameter-key",
        "A parameter's name is computed, or is neither a name nor a string.",
        "Write each name as it is, such as `{ count }`.",
    ),
    explained(
        "parameter-accessor",
        "A parameter is a getter, a setter or a method.",
        "Give each parameter as a value.",
    ),
    explained(
        "parameter-prototype",
        "The parameters set their prototype with `__proto__`.",
        "Remove `__proto__` from the parameters.",
    ),
    explained(
        "exclusion-arguments",
        "`noIntent()` has a spread argument or more than two arguments.",
        "Call it as `noIntent(text, reason)`.",
    ),
    explained(
        "exclusion-reason-missing",
        "`noIntent()` gives no reason.",
        "Say why the text stays as written, such as `noIntent('Acme Mail', 'Brand name')`.",
    ),
    explained(
        "exclusion-reason-dynamic",
        "`noIntent()` gives a reason computed at run time.",
        "Write the reason as a string literal.",
    ),
    explained(
        "exclusion-reason-empty",
        "`noIntent()` gives a blank reason.",
        "Say why the text stays as written, such as `'Brand name'`.",
    ),
    explained(
        "surrogate-escape",
        "A string spells half of a surrogate pair, which message text cannot hold.",
        "Write the whole character, or one `\\u{...}` escape for it.",
    ),
    explained(
        "template-escape-invalid",
        "A tagged template has an escape with no value.",
        "Correct the escape, or write the character itself. A backslash that a reader sees is written as four, such as `C:\\\\\\\\xampp`, since MF2 reads two as one.",
    ),
    explained(
        "receiver-evidence-invalidated",
        "Text is written to an element after code on some path may have changed what writing to it does, such as passing the element to a function.",
        "Write the text before that code, or write it with `intent()`.",
    ),
    explained(
        "receiver-binding-unsupported",
        "Text is written to an element held in `let` or `var`, at a script's top level, or through a rename made in another function.",
        "Find the element in the function that writes to it, and hold it in a `const` there, such as `const title = document.querySelector('#title')`, or write the text with `intent()`.",
    ),
    explained(
        "receiver-captured",
        "Text is written, in another function such as an event listener, to an element found in the function around it.",
        "Write the text with `intent()`, such as `status.textContent = intent('Saved')`, or find the element again in that function.",
    ),
    explained(
        "origin-argument-unsupported",
        "Text is written to an element found by something other than one string literal.",
        "Find the element with one string literal, such as `document.querySelector('#title')`, or write the text with `intent()`.",
    ),
    explained(
        "origin-scope-dynamic",
        "Text is written to an element found in a function that `with` or a direct `eval` makes dynamically scoped.",
        "Remove the `with` statement or the direct `eval`, or write the text with `intent()`.",
    ),
    explained(
        "sink-value-dynamic",
        "A value computed at run time is written to `textContent` or `innerText`, so it cannot be translated as one message and would be shown as it is.",
        "Write the whole text as one message with placeholders, such as `intent('Hello, {$name}!', { name })`, returned from the function that builds it and with `.match` for counts. Give it a date or a number itself, with its format in the message, such as `{$date :date}`. A value that is a message already is chosen in one `const`, such as `const label = busy ? intent('Saving…') : intent('Save')`, or put in with `replaceChildren(label)`. Keep a value as written with `noIntent(value, reason)` only when it must not be translated, such as a brand name or a name the user typed.",
    ),
    explained(
        "attribute-value-dynamic",
        "A value computed at run time is written to `ariaLabel`, `title`, `placeholder` or `alt`, or set as one of those attributes, so it cannot be translated as one message and would be shown as it is.",
        "Write the whole text as one message with placeholders, such as `field.title = intent('Search {$folder}', { folder })`. Give it a date or a number itself, with its format in the message, such as `{$date :date}`. A value that is a message already is chosen in one `const`, such as `const label = open ? intent('Close') : intent('Open')`, or, by a key, returned from a function, such as `case 'sent': return intent('Sent')` and `default: return noIntent('', 'No label')`. Where callers give the text, return the element and have each write it, such as `iconButton().ariaLabel = intent('Close')`. Keep a value as written with `noIntent(value, reason)` only when it must not be translated, such as a file name or a name the user typed.",
    ),
    explained(
        "sink-compound-assignment",
        "Text is updated with an operator such as `+=`, which builds it from pieces that cannot be translated as one message.",
        "Assign the whole text as one message, such as `element.textContent = intent('{$count} new', { count })`. Give it a date or a number itself, with its format in the message, such as `{$date :date}`. With `||=`, `&&=` or `??=`, assign it in an `if`, such as `if (document.title === '') document.title = intent('Inbox')`.",
    ),
    explained(
        "sink-descriptor",
        "An `mf2` declaration is written where text is shown, but a declaration is not text.",
        "Write `intent(declaration)` instead.",
    ),
    explained(
        "receiver-unproven",
        "A string is written to an element Intlify does not follow, such as a parameter, so it cannot be localized there and would be shown as it is.",
        "Write UI text with `intent()` from `intlify`, such as `element.textContent = intent('Close')`, or, for an element the page has already, find it with `document.querySelector()` or `document.getElementById()` in the function that writes to it. Keep text that must not be translated with `noIntent(text, reason)`.",
    ),
    explained(
        "text-unfollowed",
        "Text is shown through something Intlify does not localize, such as `append()`, `alert()`, `document.title`, or `innerHTML` with markup another function made, so it would be shown as it is.",
        "Write UI text with `intent()` from `intlify`, such as `document.title = intent('Inbox')`. To choose it by a key, return each from a function, such as `case 'sent': return intent('Sent')` and `default: return noIntent('', 'No title')`, and write what it returns. For text with markup in it, write each tag in the message, such as `{#kbd}K{/kbd}`, give `intentNodes()` from `intlify/dom` a function that makes each element, such as `{ kbd: () => document.createElement('kbd') }`, and put in the nodes it returns with `replaceChildren()`. Put `noIntent(markup, reason)` around markup another function made: the text in it is told of where it is written. Give a message a date or a number itself, with its format in the message, such as `{$date :date}`. Keep text that must not be translated with `noIntent(text, reason)`.",
    ),
    explained(
        "markup-text",
        "Text is written in markup that is shown, as the text of an element or in an attribute a reader is told, such as `title`, so it would be shown as it is.",
        IN_MARKUP,
    ),
    explained(
        "markup-value",
        "A value is put in markup that is shown, and nothing says that it is localized, or is no text to translate.",
        "If it is UI text the code writes, write that with `intent()` from `intlify` where it is written. For any other, such as a user's name, an icon, or markup another function made, put `noIntent(markup, reason)` around the whole markup once, or `noIntent(value, reason)` around the value. That decides about the values alone: the text written in the markup is told of still. What is marked so is shown as it is, so escape what a user wrote, as before.",
    ),
    explained(
        "markup-text-undecided",
        "Text is written in markup, and nothing localizes it, so it would be shown as written where the markup is. `noIntent()` around markup keeps the values in it, and not its text.",
        IN_MARKUP,
    ),
    explained(
        "value-preformatted",
        "A value given to a message is text the code has formatted already, so the message shows it in the form the code gave it, whatever locale it is shown in.",
        "Give the value itself, with its format in the message, such as `intent('Renews on {$date :date}', { date })`. The functions are `:date`, `:time`, `:datetime`, `:number`, `:integer`, `:percent` and `:currency`, and take as options what the code's format says, such as `{$date :date length=short}`, `{$size :number minimumFractionDigits=2 maximumFractionDigits=2}` for `toFixed(2)`, or `{$total :currency currency=USD}`, which needs its currency. Keep a value none of them formats, or one that must stay as it is, with `noIntent(value, reason)`.",
    ),
    explained(
        "text-undecided",
        "Nothing says whether a reader sees this string, so it would be shown as written if one does.",
        "If a reader sees it, write it with `intent()` from `intlify`, where the whole text is one message. If it must be shown as written, put `noIntent(text, reason)` around it. If no reader sees it, do the same, or put `/* @intlify { \"noIntent\": \"<reason>\" } */` on the line before the innermost statement that holds it: that keeps every string of the statement but those in `intent()`, so write what a reader sees with `intent()` first.",
    ),
    explained(
        "text-undecided-rest",
        "From here on, the file holds more strings nothing decides about than are listed one by one.",
        "Decide about a statement that holds many at once: `/* @intlify { \"noIntent\": \"<reason>\" } */` on the line before it keeps all of its own as written, but none inside a function, a class or a block it holds.",
    ),
    explained(
        "units",
        "The project has more source files than the analysis reads at once.",
        "Put small modules together in one file, and leave out with `sources.exclude` the files that never reach the page, such as tests.",
    ),
    explained(
        "unit-bytes",
        "A source file is larger than the analysis reads.",
        TOO_LARGE,
    ),
    explained(
        "total-bytes",
        "The source files together are larger than the analysis reads at once.",
        "Keep data that no reader sees in JSON files, which the analysis does not read, and leave out with `sources.exclude` the files that never reach the page, such as tests.",
    ),
    explained(
        "ast-nodes",
        "A source file has more syntax than the analysis reads.",
        TOO_LARGE,
    ),
    explained(
        "input-segments",
        "One string or template has more parts than the analysis reads.",
        "Split the text into smaller messages.",
    ),
    explained(
        "references",
        "A source file uses more messages than the analysis reads.",
        SPLIT_FILE,
    ),
    explained(
        "exclusions",
        "A source file has more `noIntent()` calls than the analysis reads.",
        SPLIT_FILE,
    ),
    explained(
        "parameter-bindings",
        "One call passes more parameters than the analysis reads.",
        "Pass fewer parameters, or split the message.",
    ),
    explained(
        "alias-chain",
        "An element is reached through more `const` renames than the analysis follows.",
        "Use the element through fewer renames.",
    ),
    explained(
        "tracked-origins",
        "One function finds more elements than the analysis follows.",
        SPLIT,
    ),
    explained(
        "proof-steps",
        "Following the elements of one function takes more steps than the analysis allows.",
        SPLIT,
    ),
    explained(
        "annotation-bytes",
        "An `@intlify` annotation is longer than the analysis reads.",
        "Shorten the annotation.",
    ),
    explained(
        "legacy-escape",
        "A string uses a legacy octal escape, or `\\8` or `\\9`.",
        "Write the character itself, or a `\\x` or `\\u` escape for it.",
    ),
    explained(
        "metadata-comment-form",
        "A comment names `@intlify` but is not a block comment that starts with it, so it is not read.",
        "Write the annotation as a block comment that starts with `@intlify`, such as `/* @intlify {\"description\": \"Save button\"} */`.",
    ),
    explained(
        "metadata-json-malformed",
        "What follows `@intlify` is not one JSON value.",
        "Write one JSON object after `@intlify`.",
    ),
    explained(
        "metadata-not-object",
        "The annotation's JSON value is not an object.",
        "Write a JSON object, such as `{\"description\": \"Save button\"}`.",
    ),
    explained(
        "metadata-member-duplicate",
        "The annotation names a member twice.",
        "Name each member once.",
    ),
    explained(
        "metadata-member-unknown",
        "The annotation has a member other than `sourceLocale`, `surfaceClass`, `description` and `noIntent`.",
        "Correct the member's spelling, or remove it, and the annotation with it when nothing is left.",
    ),
    explained(
        "metadata-value-not-string",
        "An annotation member's value is not a string.",
        "Write the value as a string.",
    ),
    explained(
        "metadata-value-empty",
        "An annotation member's value is blank.",
        "Give the member some text, or remove it, and the annotation with it when nothing is left.",
    ),
    explained(
        "metadata-misplaced",
        "An annotation is not directly before a statement: it is inside one, after the last, or on the line where another ends.",
        "Put the annotation on the line before the innermost statement that declares the message or holds the string, inside the function or block that holds it. A member of an object, a class field, a default value, and an arrow function without braces have none: declare the message with `mf2` and annotate that, or keep the string with `noIntent(text, reason)`.",
    ),
    explained(
        "metadata-repeated",
        "More than one annotation comes before the same statement, so none of them applies.",
        "Merge them into one annotation.",
    ),
    explained(
        "metadata-target-absent",
        "The statement after the annotation declares no message of its own.",
        "Put the annotation directly before the innermost statement that declares the message, inside the function or block that holds it. An arrow function without braces has none: declare its text with `mf2`, and annotate that. A string without a letter, such as `'\u{d7}'`, is no message unless `intent()` declares it.",
    ),
    explained(
        "metadata-target-ambiguous",
        "The statement after the annotation declares more than one message, so which one it describes is not known.",
        "Put each message in its own statement, each with its own annotation.",
    ),
    explained(
        "metadata-keeps-message",
        "The annotation keeps the strings of the statement after it as written, but the statement shows text, which is localized.",
        "Keep the text that is shown with `noIntent(text, reason)` where it is written, or remove `noIntent` from the annotation.",
    ),
    explained(
        "metadata-keeps-nothing",
        "The annotation keeps the strings of the statement after it as written, but the statement has none of its own: those inside a function, a class or a block it holds are not its own.",
        "Put the annotation on the line before the innermost statement that holds the string, inside the function or block that holds it. A class field, a default value, and an arrow function without braces have none: keep the string with `noIntent(text, reason)`. Remove an annotation that has nothing to keep.",
    ),
    explained(
        "metadata-target-reference",
        "The statement after the annotation only uses a shared declaration, whose metadata a use cannot change.",
        "Put the annotation before the `mf2` declaration instead.",
    ),
];

/// The explanation of one detail this producer defines; `None` for any
/// other detail.
#[must_use]
pub fn of_detail(detail: Detail) -> Option<Explanation> {
    DETAILS
        .into_iter()
        .find(|explanation| explanation.code == detail.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::limits::JsLimitKind;

    #[test]
    fn each_bound_is_explained() {
        for kind in [
            JsLimitKind::Units,
            JsLimitKind::UnitBytes,
            JsLimitKind::TotalBytes,
            JsLimitKind::AstNodes,
            JsLimitKind::InputSegments,
            JsLimitKind::References,
            JsLimitKind::Exclusions,
            JsLimitKind::ParameterBindings,
            JsLimitKind::AliasChain,
            JsLimitKind::TrackedOrigins,
            JsLimitKind::ProofSteps,
            JsLimitKind::AnnotationBytes,
        ] {
            assert!(
                of_detail(crate::detail::limit(kind)).is_some(),
                "{}",
                kind.as_str()
            );
        }
    }

    #[test]
    fn the_fix_of_a_computed_text_says_intent_first_and_no_intent_only_for_text_kept_as_written() {
        let fix = DETAILS
            .iter()
            .find(|explanation| explanation.code == "sink-value-dynamic")
            .unwrap()
            .fix;
        assert!(
            fix.starts_with(
                "Write the whole text as one message with placeholders, such as `intent("
            ),
            "{fix}"
        );
        let no_intent = fix.find("noIntent(value, reason)").unwrap();
        assert!(fix.find("intent(").unwrap() < no_intent, "{fix}");
        assert!(
            fix[no_intent..]
                .starts_with("noIntent(value, reason)` only when it must not be translated"),
            "{fix}"
        );
    }

    #[test]
    fn each_explanation_is_two_sentences_under_its_own_code() {
        let mut codes: Vec<&str> = DETAILS.iter().map(|explanation| explanation.code).collect();
        codes.sort_unstable();
        codes.dedup();
        assert_eq!(codes.len(), DETAILS.len());
        for explanation in DETAILS {
            for sentence in [explanation.meaning, explanation.fix] {
                assert!(sentence.ends_with('.'), "{}: {sentence}", explanation.code);
            }
            assert_eq!(
                intlify_authoring::explanation::of_detail(Detail::literal(explanation.code)),
                None,
                "{} is the shared crate's",
                explanation.code
            );
        }
        assert_eq!(
            of_detail(intlify_authoring::detail::parameter_missing()),
            None
        );
    }
}
