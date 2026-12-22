# Warnings and diagnostics

What the analysis of the sources, the configuration, and `index.html` report. [The README](../README.md) shows how to write what they ask for.

## Warnings

What does not stop a command is reported as a warning, at each place it is about: by `intlify registry update`, `intlify registry confirm`, and `intlify status` on standard error, by the dev server in its log, and by a build through Vite's warnings. Where a diagnostic stops a command or a build, those about the sources and about the text in `index.html` come with it, so one run names every text to fix; `value-preformatted` waits until every file can be read, since what a value is may depend on any of them.

A warning fails `intlify status --check`, and a production build stops while one remains, except `fallback_unused`, the notes below, and what a build says of how a translation formats a parameter; it gives the first and the last, and goes on. A build also finds what no command can, and stops at it: the text of another page it serves than `index.html` (`page-text`), and a module file of the project it bundles that Intlify does not read (`module-unread`). Its failure names each warning it stops at. A module file Intlify does not read stops a build only when the bundle holds it, so one that only development uses does not; a script written in a page does, and so does every other warning of the project, whatever the bundle holds. What the bundle holds is known only once it is made, when Vite has emptied the output directory, so build into a directory that nothing serves. The plugin's `stopOnWarnings: false` builds anyway. The dev server never stops at a warning: it logs each once, as it finds it.

Two warnings are notes on what two places of the project say of one text together: a string localized as it is while the same text is kept as written elsewhere (`text-kept-elsewhere`), and a message declared in more than one place (`message-repeated`). Either may be what you want, so they fail no check, and only the commands give them, once no diagnostic stops them, not the dev server or a build. Each is gone once the source says what is meant, as its fix shows.

## Diagnostics

`intlify registry update` and a build stop at a diagnostic that blocks the analysis, and report one that does not block it as a warning. The text a command, a build, or the dev server writes names each kind once, by its code, with what the code means and how to fix it, and then each place it is at, with the text there, one line each:

```text
sink-value-dynamic: A value computed at run time is written to `textContent` or `innerText`, so it cannot be translated as one message and would be shown as it is.
fix: Write the whole text as one message with placeholders, such as `intent('Hello, {$name}!', { name })`, returned from the function that builds it and with `.match` for counts. Give it a date or a number itself, with its format in the message, such as `{$date :date}`. Keep a value as written with `noIntent(value, reason)` only when it must not be translated, such as a brand name or a name the user typed.
  src/page.ts:35:26  'Hello, ' + view.name + '!'
  src/page.ts:41:22  'Seats: ' + seats
```

A place a diagnostic about one parameter is at names the parameter before its text, as in `src/app.ts:3:5  ($name)  intent('Hi {$who}')`, and one about a bound of the analysis names the bound. A message that is not valid MF2 is reported by the parser's code, such as `unclosed-expression`, with the parser's description of what is wrong. With `--json`, each diagnostic is an item of its own, with its code, what it means, how to fix it, and its place.

| Code | What it means | How to fix it |
| --- | --- | --- |
| `alias-chain` | An element is reached through more `const` renames than the analysis follows. | Use the element through fewer renames. |
| `annotation-bytes` | An `@intlify` annotation is longer than the analysis reads. | Shorten the annotation. |
| `ast-nodes` | A source file has more syntax than the analysis reads. | Split the code into smaller functions or files. |
| `attribute-value-dynamic` | A value computed at run time is written to `ariaLabel`, `title`, `placeholder` or `alt`, or set as one of those attributes, so it cannot be translated as one message and would be shown as it is. | Write the whole text as one message with placeholders, such as `field.title = intent('Search {$folder}', { folder })`. Give it a date or a number itself, with its format in the message, such as `{$date :date}`. Keep a value as written with `noIntent(value, reason)` only when it must not be translated, such as a file name or a name the user typed. |
| `authoring-form-unsupported` | Intlify's functions or a place Intlify follows are used in a form it does not read. | Write the text with `intent()`, `mf2`, `intentNodes()` or `noIntent()` in the forms the README shows. |
| `authoring-identity-conflict` | Several IDs compete for one message, or the registry conflicts with the sources. | Undo the edit that caused it, or choose with the `intlify registry confirm` commands the update prints. |
| `authoring-identity-update-required` | A new or moved message has no ID in the registry yet. | Run `intlify registry update`, or start the dev server with `devUpdates`. |
| `authoring-input-invalid` | The source or what was read with it is malformed or does not fit together. | Fix the source at this place; if it looks right, report it to Intlify. |
| `authoring-metadata-invalid` | An `@intlify` annotation is malformed, repeated, misplaced, or redefines a message. | Write one annotation as a block comment directly before the statement that declares the message. |
| `authoring-parameter-mismatch` | The parameters a call passes do not match the parameters the message uses. | Pass exactly the parameters the message's placeholders name, each once. |
| `authoring-resource-limit` | The source exceeds a bound of the analysis. | Split the code or the message into smaller parts. |
| `authoring-source-dynamic` | A message or a reference to one is not known before run time. | Write the message as a literal, or declare it with `mf2` and pass the declaration. |
| `authoring-source-locale-invalid` | The source locale is not one Intlify accepts. | Write a locale such as `en` or `pt-BR`. |
| `authoring-source-locale-missing` | No source locale applies to this message. | Set `defaultSourceLocale` in the configuration file. |
| `authoring-surface-class-invalid` | The message's surface class is missing or not one Intlify knows. | Remove the `surfaceClass` annotation, so that the default applies. |
| `conditional-selection` | `intent()` chooses with a condition among something other than `mf2` declarations. | Declare each message with `mf2` and choose among the declarations, such as `intent(done ? saved : saving)`, or write one message with `.match`. |
| `declaration-alias` | `intent()` names a binding that only renames an `mf2` declaration. | Pass the declaration by the name it is declared or imported with. |
| `declaration-read` | An `mf2` declaration is read as a value, but a declaration has no text until a use formats it. | Pass the declaration to `intent()` or `intentNodes()`, and use what they return. |
| `element-accessor` | The mapping of `intentNodes()` has a getter, a setter or a method. | Give each element as a property whose value is a function, such as `link: () => anchor`. |
| `element-key` | The mapping of `intentNodes()` has a computed name. | Write each name as it is, such as `link`. |
| `element-prototype` | The mapping of `intentNodes()` sets its prototype with `__proto__`. | Remove `__proto__` from the mapping. |
| `element-spread` | The mapping of `intentNodes()` spreads another object. | Name each element in the mapping itself. |
| `elements-opaque` | The mapping of `intentNodes()` is not an object literal, or a `const` or an import that holds one. | Write the mapping as an object literal, such as `{ link: () => anchor }`, or as a `const` that holds one. |
| `elements-written` | Code changes a property of an object that `intentNodes()` takes as its mapping. | Leave the mapping as it is declared; make another object for other elements. |
| `exclusion-arguments` | `noIntent()` has a spread argument or more than two arguments. | Call it as `noIntent(text, reason)`. |
| `exclusion-reason-dynamic` | `noIntent()` gives a reason computed at run time. | Write the reason as a string literal. |
| `exclusion-reason-empty` | `noIntent()` gives a blank reason. | Say why the text stays as written, such as `'Brand name'`. |
| `exclusion-reason-missing` | `noIntent()` gives no reason. | Say why the text stays as written, such as `noIntent('Acme Mail', 'Brand name')`. |
| `exclusions` | A source file has more `noIntent()` calls than the analysis reads. | Split the code into smaller functions or files. |
| `explicit-forms-nested` | `intent()` and `noIntent()` are nested, so one text is both translated and kept as written. | Use only one of them for the text. |
| `host-syntax-invalid` | The file is not valid JavaScript or TypeScript. | Fix the syntax error that TypeScript reports for this file. |
| `import-form-unsupported` | An Intlify entry is imported other than by a named import. | Import the names directly, such as `import { intent, mf2 } from 'intlify'`. |
| `input-segments` | One string or template has more parts than the analysis reads. | Split the text into smaller messages. |
| `intent-arguments` | `intent()` has no message, a spread argument, or more than two arguments. | Call it as `intent(message)` or `intent(message, parameters)`. |
| `intent-nodes-arguments` | `intentNodes()` has no message or no mapping, a spread argument, or more than three arguments. | Call it as `intentNodes(message, mapping)` or `intentNodes(message, mapping, parameters)`. |
| `intrinsic-use-unsupported` | `intent`, `mf2`, `intentNodes` or `noIntent` is used other than in a direct call, or for `mf2` as a template tag. | Call it directly, such as `intent('Save')`; do not assign, pass, export or call it optionally. |
| `legacy-escape` | A string uses a legacy octal escape, or `\8` or `\9`. | Write the character itself, or a `\x` or `\u` escape for it. |
| `markup-element-missing` | `intentNodes()` has no element for a markup name that the message uses. | Add a function for the name to the mapping, such as `{ link: () => anchor }`, or remove that markup from the message. |
| `markup-not-assembled` | The message has markup, but it is only formatted to text, so the markup is never shown. | Assemble the message into nodes with `intentNodes()` from `intlify/dom`, or remove the markup. |
| `markup-unnested` | The message's markup does not nest: one element closes before an element opened inside it. | Close each markup element before the element that contains it, such as `{#b}{#i}text{/i}{/b}`. |
| `message-dynamic` | The message is computed at run time, so it cannot be translated. | Write the message as a literal, or declare it with `mf2` and pass the declaration. |
| `message-repeated` | The same message is declared in more than one place, so it is translated more than once, and its translations may differ; this stops nothing. | Declare it once with `mf2`, in a `const` right after the imports at the top of the file, or, where more than one file uses it, in a file that holds only such declarations. Use that in each place with `intent()`, or `intentNodes()` where it holds markup, and run `intlify registry update`. It may then have the translations of any one of the places, or none: check them with `intlify sync --revise` and its place, and change those that do not fit. If it means something else in one of the places, say what each is for with a `description`, in an annotation before a statement that declares it alone, and import its translations once more. |
| `metadata-comment-form` | A comment names `@intlify` but is not a block comment that starts with it, so it is not read. | Write the annotation as a block comment that starts with `@intlify`, such as `/* @intlify {"description": "Save button"} */`. |
| `metadata-json-malformed` | What follows `@intlify` is not one JSON value. | Write one JSON object after `@intlify`. |
| `metadata-keeps-message` | The annotation keeps the strings of the statement after it as written, but the statement shows text, which is localized. | Keep the text that is shown with `noIntent(text, reason)` where it is written, or remove `noIntent` from the annotation. |
| `metadata-keeps-nothing` | The annotation keeps the strings of the statement after it as written, but the statement has none of its own: those inside a function, a class or a block it holds are not its own. | Put the annotation on the line before the innermost statement that holds the string, inside the function or block that holds it. A class field, a default value, and an arrow function without braces have none: keep the string with `noIntent(text, reason)`. Remove an annotation that has nothing to keep. |
| `metadata-member-duplicate` | The annotation names a member twice. | Name each member once. |
| `metadata-member-unknown` | The annotation has a member other than `sourceLocale`, `surfaceClass`, `description` and `noIntent`. | Remove the member, or correct its spelling. |
| `metadata-misplaced` | An annotation is not directly before a statement: it is inside one, after the last, or on the line where another ends. | Put the annotation on the line before the innermost statement that declares the message or holds the string, inside the function or block that holds it. A class field, a default value, and an arrow function without braces have none: declare the message with `mf2` and annotate that, or keep the string with `noIntent(text, reason)`. |
| `metadata-not-object` | The annotation's JSON value is not an object. | Write a JSON object, such as `{"description": "Save button"}`. |
| `metadata-repeated` | More than one annotation comes before the same statement, so none of them applies. | Merge them into one annotation. |
| `metadata-target-absent` | The statement after the annotation declares no message of its own. | Put the annotation directly before the innermost statement that declares the message, inside the function or block that holds it. An arrow function without braces has none: declare its text with `mf2`, and annotate that. |
| `metadata-target-ambiguous` | The statement after the annotation declares more than one message, so which one it describes is not known. | Put each message in its own statement, each with its own annotation. |
| `metadata-target-reference` | The statement after the annotation only uses a shared declaration, whose metadata a use cannot change. | Put the annotation before the `mf2` declaration instead. |
| `metadata-value-empty` | An annotation member's value is blank. | Give the member some text, or remove it. |
| `metadata-value-invalid` | An annotation's value is empty or longer than allowed. | Give the value some text, or shorten it. |
| `metadata-value-not-string` | An annotation member's value is not a string. | Write the value as a string. |
| `module-reference` | `intent()` names an import that is not an `mf2` declaration of a source file Intlify follows. | Import the declaration by a relative path from the file under `src` that exports it. |
| `module-unread` | A module the build bundles is not a source file Intlify reads, so its text is shown as written in every locale. | Move the module to a `.ts`, `.mts`, `.js` or `.mjs` file under `src`, outside a hidden directory, that no pattern of `sources.exclude` matches, import it by the name of that file, and write its UI text with `intent()`. |
| `occurrence-owner-foreign` | A place belongs to another project than the one analyzed. | This is not caused by the source; report it to Intlify with the code that shows it. |
| `occurrence-role-invalid` | A place was given a role other than a declaration's. | This is not caused by the source; report it to Intlify with the code that shows it. |
| `origin-argument-unsupported` | Text is written to an element found by something other than one string literal. | Find the element with one string literal, such as `document.querySelector('#title')`, or write the text with `intent()`. |
| `origin-scope-dynamic` | Text is written to an element found in a function that `with` or a direct `eval` makes dynamically scoped. | Remove the `with` statement or the direct `eval`, or write the text with `intent()`. |
| `page-text` | Text in an HTML page, or in an attribute of it a reader is told, such as `alt` or `placeholder`, is not read, so it is shown as written in every locale. | Write UI text in a source file with `intent()`, such as `document.title = intent('Inbox')`; mark text that stays as written, such as a language's own name, with `translate="no"`, unless code writes to its element too: leave that element empty. |
| `page-unread` | `index.html` is not read, so its text is not checked; a page is read when it is a regular file of UTF-8 text of at most 1 MiB in the project. | Keep `index.html` a regular file of UTF-8 text of at most 1 MiB in the project, with its UI text written in source files. |
| `parameter-accessor` | A parameter is a getter, a setter or a method. | Give each parameter as a value. |
| `parameter-bindings` | One call passes more parameters than the analysis reads. | Pass fewer parameters, or split the message. |
| `parameter-duplicate` | The call passes the same parameter more than once. | Pass each parameter once. |
| `parameter-extra` | The call passes a parameter that the message does not use. | Remove it from the parameters, or use it in the message as a placeholder. |
| `parameter-key` | A parameter's name is computed, or is neither a name nor a string. | Write each name as it is, such as `{ count }`. |
| `parameter-missing` | The message uses a parameter that the call does not pass. | Pass a value for it in the parameters, such as `intent('Hello, {$name}!', { name })`. |
| `parameter-prototype` | The parameters set their prototype with `__proto__`. | Remove `__proto__` from the parameters. |
| `parameter-spread` | The parameters spread another object. | Name each parameter in the object itself. |
| `parameters-opaque` | The parameters of the call are not an object literal. | Write them as an object literal, such as `{ name: user.name }`. |
| `proof-steps` | Following the elements of one function takes more steps than the analysis allows. | Split the code into smaller functions or files. |
| `receiver-binding-unsupported` | Text is written to an element held in `let` or `var`, at a script's top level, or through a rename made in another function. | Hold the element in a `const` in the function that writes to it, or write the text with `intent()`. |
| `receiver-captured` | Text is written, in another function such as an event listener, to an element found in the function around it. | Write the text with `intent()`, such as `status.textContent = intent('Saved')`, or find the element again in that function. |
| `receiver-evidence-invalidated` | Text is written to an element after code on some path may have changed what writing to it does, such as passing the element to a function. | Write the text before that code, or write it with `intent()`. |
| `receiver-unproven` | A string is written to an element Intlify does not follow, such as a parameter, so it cannot be localized there and would be shown as it is. | Write UI text with `intent()`, such as `element.textContent = intent('Close')`, or find the element with `document.querySelector()` or `document.getElementById()` in the function that writes to it. Keep text that must not be translated with `noIntent(text, reason)`. |
| `references` | A source file uses more messages than the analysis reads. | Split the code into smaller functions or files. |
| `sink-compound-assignment` | Text is updated with an operator such as `+=`, which builds it from pieces that cannot be translated as one message. | Assign the whole text as one message, such as `element.textContent = intent('{$count} new', { count })`. Give it a date or a number itself, with its format in the message, such as `{$date :date}`. |
| `sink-descriptor` | An `mf2` declaration is written where text is shown, but a declaration is not text. | Write `intent(declaration)` instead. |
| `sink-value-dynamic` | A value computed at run time is written to `textContent` or `innerText`, so it cannot be translated as one message and would be shown as it is. | Write the whole text as one message with placeholders, such as `intent('Hello, {$name}!', { name })`, returned from the function that builds it and with `.match` for counts. Give it a date or a number itself, with its format in the message, such as `{$date :date}`. Keep a value as written with `noIntent(value, reason)` only when it must not be translated, such as a brand name or a name the user typed. |
| `source-locale-absent` | No source locale applies to this message. | Set `defaultSourceLocale` in the configuration file. |
| `source-locale-rejected` | The source locale an annotation names for this message is not accepted. | Remove the `sourceLocale` annotation, so that the message is in the configuration's `defaultSourceLocale`. |
| `surface-class-absent` | No surface class applies to this message. | Remove the `surfaceClass` annotation, so that the default applies. |
| `surface-class-unknown` | The surface class an annotation names is not one Intlify knows. | Remove the `surfaceClass` annotation, so that the default applies. |
| `surrogate-escape` | A string spells half of a surrogate pair, which message text cannot hold. | Write the whole character, or one `\u{...}` escape for it. |
| `table-stored` | Code puts a `const` object whose values are text written with `intent()` or `noIntent()`, or an object in it, in another object, where its text could be changed unseen. | Put a text of it there, such as `labels.title`, or `String(labels[key])` where a key chooses one, or a whole copy, such as `structuredClone(labels)`. `{ ...labels }` shares the objects in it. |
| `table-written` | Code changes a property of a `const` object whose values are text written with `intent()` or `noIntent()`. | Leave the object as it is declared; make another object for other text. |
| `template-escape-invalid` | A tagged template has an escape with no value. | Correct the escape, or write the character itself. |
| `template-substitution` | The message is a template literal with substitutions, so its text is not known before run time. | Write each value as a placeholder and pass it as a parameter, such as `intent('Hello, {$name}!', { name })`. |
| `text-kept-elsewhere` | This string is localized, but the same text is kept as written elsewhere, so a translation may change it in one place alone; this stops nothing. | If it must stay as written here too, such as a brand name, write it with `noIntent(text, reason)`. If it is UI text here, write it with `intent()`, which says so. Where it has an ID already, the update then asks whether to continue it, and its translations are to be imported once more. |
| `text-undecided-rest` | From here on, the file holds more strings nothing decides about than are listed one by one. | Decide about a statement that holds many at once: `/* @intlify { "noIntent": "<reason>" } */` before it keeps all of its own as written. |
| `text-undecided` | Nothing says whether a reader sees this string, so it would be shown as written if one does. | If a reader sees it, write it with `intent()`, where the whole text is one message. If none does, or it must stay as written, say so: with `noIntent(text, reason)` around it, or, where no reader sees it, with `/* @intlify { "noIntent": "<reason>" } */` on the line before the innermost statement that holds it. |
| `text-unfollowed` | Text is shown through something Intlify does not localize, such as `innerHTML`, `append()`, `alert()` or `document.title`, so it would be shown as it is. | Write UI text with `intent()`, such as `document.title = intent('Inbox')`, or with `intentNodes()` from `intlify/dom` when it holds markup, put into the element with `replaceChildren()`. Give a message a date or a number itself, with its format in the message, such as `{$date :date}`. Keep text that must not be translated with `noIntent(text, reason)`. |
| `total-bytes` | The source files together are larger than the analysis reads at once. | Split the code into smaller functions or files. |
| `tracked-origins` | One function finds more elements than the analysis follows. | Split the code into smaller functions or files. |
| `unit-bytes` | A source file is larger than the analysis reads. | Split the code into smaller functions or files. |
| `unit-not-text` | The file is not UTF-8 text. | Save the file as UTF-8. |
| `units` | The project has more source files than the analysis reads at once. | Split the code into smaller functions or files. |
| `unrepresentable-scalar` | The text holds a character that MF2 message text cannot carry. | Remove the character, or pass it as the value of a parameter. |
| `usage-profile-unregistered` | A usage was given without a usage profile. | This is not caused by the source; report it to Intlify with the code that shows it. |
| `value-preformatted` | A value given to a message is text the code has formatted already, so the message shows it in the form the code gave it, whatever locale it is shown in. | Give the value itself, with its format in the message, such as `intent('Renews on {$date :date}', { date })`. The functions are `:date`, `:time`, `:datetime`, `:number`, `:integer`, `:percent` and `:currency`, and take as options what the code's format says, such as `{$date :date length=short}`, `{$size :number minimumFractionDigits=2 maximumFractionDigits=2}` for `toFixed(2)`, or `{$total :currency currency=USD}`, which needs its currency. Keep a value none of them formats, or one that must stay as it is, with `noIntent(value, reason)`. |
