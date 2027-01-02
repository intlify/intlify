# intlify

Write the UI text of an application in its source, and let Intlify localize it.

This package stays private while Intlify is experimental. Its root entry exports only the authoring intrinsics `intent`, `mf2`, and `noIntent`, and its `intlify/dom` entry only `intentNodes`. A build integration replaces every call to them and removes the import, so none of them runs in an application; calling one that was not replaced throws. `intlify/runtime` is for the application's startup code, `intlify/vite` for its Vite configuration, and `intlify/dev` for its tests.

Coding agents: read [AGENTS.md](./AGENTS.md) in this package before changing UI text, the configuration, or anything under `.intlify/`. The reference is in [docs](./docs): [the commands](./docs/commands.md), [the configuration file](./docs/configuration.md), [the functions a message may use](./docs/functions.md), and [the warnings and diagnostics](./docs/diagnostics.md).

## Getting started

The commands below are experimental: they exist only in a build of the command line with its `experimental` feature, and what they write is marked as test-owned. Intlify builds an application only with Vite for now, Vite+ included, through its plugin `intlify/vite`. An application written without Intlify has [some code to move](#adding-intlify-to-an-existing-application) before these steps.

1. Create the configuration file, and have Intlify read the sources:

   ```sh
   intlify init --target-locale ja
   ```

   `intlify init` writes `intlify.config.json` with one profile, `app`, which leaves the tests and the mocks under `src` out of the source files with [four patterns](./docs/configuration.md#files-that-are-no-source-files), and creates the registry in `.intlify/registry`. It also points coding agents at this package's guide, in a short section it adds to the `AGENTS.md` beside the configuration file, a file it creates when there is none; in a monorepo, that is the package's `AGENTS.md`, not the root's. A `CLAUDE.md` beside it keeps Claude Code from reading `AGENTS.md`, so one that is there gets the line `@AGENTS.md` at its top, unless it has the line already, with nothing above it that may open code or HTML. One that is a link, or that Git wrote as a file in place of one, is left alone: when it leads to another file than the `AGENTS.md` beside it, add the line to that file yourself. Do so, too, in a `CLAUDE.md` in another directory, such as `@../AGENTS.md` in `.claude/CLAUDE.md`. `--no-agents` leaves both files alone. `init` asks nothing and writes nothing over an existing configuration file or registry. When it cannot write one of these files, it tries to put the others back as they were, and tells you when the section may still be in `AGENTS.md`. `--source-locale` names the locale UI text is written in (`en` by default), `--target-locale` each locale to translate it into, and `--project` the project's ID (by default made from the `package.json` name, else the directory's name). A locale that shares most of its text with another, as `fr-CA` does with `fr`, may [fall back to it](./docs/configuration.md#falling-back-to-another-locale), so that only the messages that differ are translated.

   Intlify reads each `.ts`, `.mts`, `.js`, and `.mjs` file under `src`. [Which files are source files](./docs/configuration.md#which-files-are-source-files) says more, such as how many there may be.

2. Settle what `init` names. It reads the sources as `intlify registry update` does: it gives each message in them an ID, and names the places where text would be shown as written, and the strings only their author can decide about. Of `src/counter.ts`,

   ```ts
   const CLOSING_KEYS = ['Enter', 'Escape']

   export function show(element: HTMLElement, key: string, count: number): void {
     element.hidden = CLOSING_KEYS.includes(key)
     element.innerHTML = `Count is ${count}`
   }
   ```

   it says, with what each means and how to fix it:

   ```text
   Error: Couldn't read the sources. 1 diagnostic stops the command.
     markup-text: Text is written in markup that is shown, …
       src/counter.ts:5:23  `Count is ${count}`

   Warning: The project has 2 warnings that stop a production build
     text-undecided: Nothing says whether a reader sees this string, …
       src/counter.ts:1:23  'Enter'
       src/counter.ts:1:32  'Escape'
   ```

   A reader sees the first, so it becomes a message. No reader sees the names of the keys, so an annotation says that they stay as written, and why:

   ```ts
   import { intent } from 'intlify'

   /* @intlify { "noIntent": "The names of keys" } */
   const CLOSING_KEYS = ['Enter', 'Escape']

   export function show(element: HTMLElement, key: string, count: number): void {
     element.hidden = CLOSING_KEYS.includes(key)
     element.textContent = intent('Count is {$count :number}', { count })
   }
   ```

   `{$count :number}` writes the count as the locale does, such as `1,000`; `{$count}` alone writes its digits, `1000`. [Strings nothing decides about](#strings-nothing-decides-about) shows each choice there is. Where an error stops it, `init` gives no ID and exits `1`, but what it wrote stays: fix each place and run `intlify registry update`, not `init` again, until nothing is named. Of an application with much to settle, a command lists [as much as a reader takes in](./docs/commands.md#how-much-it-writes): the first places of each kind, and the files to settle first, with the `intlify status` that lists more of what is in them. Settle what that one lists, and run `intlify registry update` again, which names the next part. What need not be settled before the application ships again can be [put off](#putting-off-what-is-not-settled). A coding agent can settle the list, since [its guide](./AGENTS.md#deciding-about-each-string) says how to decide about each; `intlify status --kept` then lists the text it kept as written, with the reasons, for you to read. `--no-register` reads no source, and turns the check of every string [off](./docs/configuration.md#asking-about-every-string); the first `intlify registry update` then gives the IDs.

3. Add the plugin to the Vite configuration:

   ```ts
   import intlify from 'intlify/vite'
   import { defineConfig } from 'vite'

   export default defineConfig({
     plugins: [intlify({ devUpdates: true })]
   })
   ```

   A Vite+ project imports `defineConfig` from `vite-plus` instead. Name it before any other plugin with `enforce: 'pre'` that changes a source file, since a build stops at a source changed before Intlify reads it. The plugin takes, all of them optional:

   | Option | What it does |
   | --- | --- |
   | `config` | Names the configuration file, relative to the Vite root (`intlify.config.json` by default) |
   | `profile` | Names the profile, when the file declares several |
   | `devUpdates` | With `true`, the dev server updates the registry each time a source file changes. Until the registry is updated, by that or by `intlify registry update`, a message without an ID makes every source file fail on the dev server. As each save is an update of its own, a message moved to another file gets a new ID there, without its translations: stop the server for such a move, and update once every file is saved. While a message is commented out, the server updates nothing, so that the message keeps its ID: run `intlify registry update` to go on without it. Where the same save writes another message with that text, the ID may go on with that one. A build never updates the registry |
   | `stopOnWarnings` | With `false`, a production build goes on where [a warning](./docs/diagnostics.md#warnings) would stop it |
   | `devCheck` | With `false`, the pages of the dev server do not [check themselves while they run](#checking-the-running-page) |

   Vite builds a worker with the plugins of its `worker.plugins` alone, so a project whose worker uses Intlify names the plugin there too, and the format that lets a module wait for `createLocalizer()` at its top: `worker: { format: 'es', plugins: () => [intlify()] }`.

4. Write UI text in the source, in the source locale: as a string literal on an element [Intlify follows](#where-text-is-shown), such as `save.textContent = 'Save'`, and with `intent()` anywhere else. Keep text that stays as written with `noIntent()`. Then have the entry module create a Localizer for the locale it shows and instantiate the rest for it, as [Files and Localizers](#files-and-localizers) shows, and set the document's `lang`.

   A string literal written to an element is the text itself, its braces included. What `intent()` and `mf2` take is a message of [MessageFormat 2](https://unicode.org/reports/tr35/tr35-messageFormat.html), where `{$name}` is the value of `name`, so a brace or a backslash to show has a backslash before it. JavaScript reads one backslash of a string or a template itself: `intent('Write \\{name\\} where the name goes')` shows `Write {name} where the name goes`, and ``mf2`C:\\\\mail` `` shows `C:\mail`. Without them, `{name}` is the word itself, and shows as `name`.

5. After editing UI text, run `intlify registry update`. It gives each new message an ID, and names what is left to decide about, as `init` does. Where the sources cannot be read, it stops and names the places; where an edit does not show whether a message is a new one, as one that moves or splits a text does not, it stops and prints the `intlify registry confirm` commands to choose with. It retires the ID of a message that is gone, and stops while the text of one is still there but a message no more, as when its import is misspelt, so that the message [keeps its ID](./docs/commands.md#a-message-that-is-gone) and its translations. It records the change it is made from, and stops too where one is too large to record, such as other quotes around each of a thousand messages of one file: bring such a change in part by part, with an update after each.

6. To translate, run `intlify sync`. It writes `.intlify/work-set.json`, one item for each message and locale without a translation; run again, it keeps each candidate already filled for a message that has not changed, and says how many it kept and dropped. Fill each item's `candidate` with the translation in MF2, using the parameters of its `source`, and run `intlify import`, which checks every item and writes each candidate into `.intlify/store`, or writes nothing and names the problems, the first few of many. It takes a candidate that is the same as its `source` in another language too, and warns of it (`candidate_unchanged`), as it may be one left to translate. An item of a count, filled in Japanese, which has no `one` form:

   ```json
   {
     "intentId": "3f7b5f6aca3b7830382a1ffcaaa3b92e",
     "intentRevision": "sha256:c9fd35b425f94092930251b43f4bf03f1b7845d30345fd874b7efa44fa2e58be",
     "locale": "ja",
     "sourceLocale": "en",
     "place": "src/inbox.ts:9:20",
     "text": "mf2`.input {$count :number}\\n.match $count\\n0 {{No…",
     "source": ".input {$count :number}\n.match $count\n0 {{No messages}}\none {{{$count} message}}\n* {{{$count} messages}}",
     "parameters": [{ "name": "count", "kind": "number" }],
     "description": "How many messages the inbox holds",
     "candidate": ".input {$count :number}\n.match $count\n0 {{メッセージはありません}}\n* {{{$count} 件のメッセージ}}"
   }
   ```

   Write only `candidate`. The rest says what to translate: `source` is the message in MF2, `parameters` what it takes and of which kind, `description` [what the source says the message is for](#saying-what-a-message-is-for), and `place` and `text` where it is written. A text written to an element without `intent()` also has a `usage`, where it shows: `text-content`, or the attribute, such as `placeholder`. A message of several lines, such as one with `.match`, is still one JSON string, with each line break written as `\n`, as in `source`.

   When a message changed since it was translated, its item shows the translation from before as `previous`, to start from. An item with `"optional": true` may be left empty, as its locale [falls back to another](./docs/configuration.md#falling-back-to-another-locale), or as it is there to revise a translation. Its `current` is what a build shows there now, as the `message` and the `locale` it is written in; it has none where a build stops now. Once another item of the same work set is filled in, the locale may show that instead.

   To revise a translation, name its message by the place `intlify status --path <FILE>` shows, as in `intlify sync --revise src/app.ts:9:23`. The work set then also has an optional item for each locale the message is translated into, with the translation there is as its `current`, which is in the item's own `locale`. `intlify import` replaces each one whose `candidate` is filled, and leaves the others as they are. The items to translate in the same work set have to be filled as well. They come first, then the items that revise a translation, then the other optional ones, each group in the order of the source.

   `intlify status` shows each message, its ID, and the state of its translation into each requested locale, or, of more than [it writes at once](./docs/commands.md#how-much-it-writes), only those that lack a current translation; [`--path`](./docs/commands.md#a-part-of-the-project) shows each of one file or directory. With `--check`, it also exits `1` while a translation is missing, stale, or not valid, or a warning remains, such as of text in `index.html`, so a script or a coding agent can stop on it. A production build stops at each of these too, and at what only a build finds, such as a module it bundles from outside `src`. A message that [falls back to another locale](./docs/configuration.md#falling-back-to-another-locale), shown as `fallback`, passes the check without a translation of its own, and [some warnings](./docs/diagnostics.md#warnings), such as one of the configuration, do not fail it. A place that was [put off](#putting-off-what-is-not-settled) and is gone from the sources does, but stops no build. It also says how much text the project keeps as written on purpose, with `noIntent()`, with an annotation, or with `translate="no"` in `index.html` or in markup the code writes; `--kept` lists each of them in place of the messages, with its place and the reason given for it, for whoever checks that none of it is text a reader would want in their own language; the list shows the start of a long text, and `--json` holds it whole.

7. Build. A production build stops while a translation it needs is missing, stale (the message changed since it was translated), or not valid, and names each by its message and locale, or the first of many, with the commands that make them. It stops too while [a warning](./docs/diagnostics.md#warnings) remains that fails `intlify status --check`, whether the application loads the runtime or not, and at what only it sees: the text of another page it serves than `index.html`, and a module it bundles that Intlify does not read, such as one outside `src`. The dev server logs the same, and stops at none, except at a module it cannot make, whose code [Files and Localizers](#files-and-localizers) rules out, such as a statement at its top that formats a message. A build makes every module from one state of the project, the one it began with: where the configuration, the identity registry, the Store, or a source is no longer the same at its end, it stops and names what changed, such as `the Store changed during the build`. Into its output directory, it writes `intlify-release.json`, the Release manifest, which records what the build read, the definition each message selected in each locale, and the digest of each file that holds a generated module or a lowered unit, but for those of a worker, which Vite builds apart; two builds of the same project write the same manifest. `intlify release verify <dir>` checks a copy of the output, such as a deployment, against it (`dir` is `dist` unless named): it names each file that is missing, differs, or is not a regular file inside the directory, as a link that leads out of it, and a manifest changed after the build, and exits `1`.

### Adding Intlify to an existing application

An application written without Intlify takes the steps above, after one of its own. Take them on a branch, since a production build passes only once all of its text is settled, or [put off](#putting-off-what-is-not-settled).

First, move the code that runs while a module loads into functions. There is no [Localizer](#files-and-localizers) yet when it runs, so it can show no message. The entry module is the usual place for it. Leave the code in its file, but put all of it in one function, an `async` one where the code waits with `await`. Its types go in with it, as a type outside the function cannot name what the code declares. Only the imports stay outside, and each statement with `declare`, such as `declare global`, with the types it names. Where one of these names something that went in, as `typeof router` does, write its type out instead:

```ts
// src/main.ts, the entry module until now
import { load } from './store'

export function start(): void {
  const app = document.querySelector('#app')!
  // … and all the rest, as it was
}
```

Then write a new entry module, which creates the Localizer for [the locale it chooses](#loading-a-locale), and have `index.html` load that one:

```ts
// src/entry.ts
import { createLocalizer } from 'intlify/runtime'

import * as main from './main'

const locale = navigator.language.startsWith('ja') ? 'ja' : 'en'
document.documentElement.lang = locale

const localizer = await createLocalizer({ locale })
localizer.instantiate(main).start()
```

- What other files import from the old entry module goes to a file of its own.
- `DOMContentLoaded` may have passed when `start()` is called, and so may `load`. What waited for the first waits only while `document.readyState` is `'loading'`, what waited for the second only while it is not `'complete'`, and otherwise it is done at once. What needs another script in the page's HTML waits for `load` instead, as that script may not have run yet; where it is a module, import it.
- Move code before `intlify init` rather than after it, since no message has an ID until then. Later an update may ask which ID a message that moved goes on with, even one that only went into a function of its file: run the command it prints that keeps the IDs.

Then go on with `intlify init`. While an error stops it, it cannot tell yet which code shows a message, so it names what is left at the top of the other files once the errors are gone. Beside the text it names, this is what an application usually has to change:

- Text joined from pieces, with `+` or a template, becomes one message with the values as its parameters, and a plural chosen by the code becomes a [`.match`](#numbers-and-plural-forms).
- A number, an amount, or a date that the code formats is given to the message as it is, [with the function that formats it](#from-intl-to-mf2).
- Text in `index.html` or in a JSON file goes to a source file. No command asks about what a JSON file holds.
- The text of an error the page shows, such as `throw new Error('Not a MIDI file')`, is written with `intent()` too. No command asks about the text of an error, as mostly developers read it, so look through those yourself.
- An import that names a source file through an alias, such as `@/inbox`, becomes a relative path. No command names one: the dev server and a build stop at it.
- A test that compares a text with a value in it takes U+2068 and U+2069, which stand around each value, out first.

Once nothing is named, read what `intlify status --unasked` lists, and open each page on the dev server in another locale than the source's, where [it names](#checking-the-running-page) each text that reached it past Intlify.

### Putting off what is not settled

An application may have more to settle than there is time for before it ships again. `intlify defer` records places as not settled yet, and from then on they stop no command, no dev server, and no build, so the rest can be translated and shipped:

```sh
intlify defer --all
intlify registry update
```

`--all` is for every place that is left, but for those of the pages a build serves besides `index.html`: name each of these once, as in `intlify defer --path about.html`. In its place, `--path src/legacy` puts off only what one file or directory holds, such pages left out as well, and `--kind text-undecided` only what has one code.

It changes no source, and it settles nothing: until a deferred place is settled, its text may be shown as written in every locale. Whether to ship it so is for a person to decide, so a coding agent runs `intlify defer` [only when it is asked to](./AGENTS.md#putting-places-off).

- **What to leave out first.** Name what never reaches the page, such as the fixtures of a test, in [`sources.exclude`](./docs/configuration.md#files-that-are-no-source-files). Nobody would come to settle it, and the count would not go down.
- **What can be put off** is text that is shown without being settled, and each string and text that a warning asks about; [docs/commands.md](./docs/commands.md#places-that-are-put-off) lists the codes. A mistake in an `intent()`, a statement at the top of a module that shows a message, and a missing translation cannot be, nor can a module that Intlify does not read. A text that Intlify follows by itself, such as that of `button.textContent = 'Save'`, is a message already, so it has to be translated before a build passes.
- **What stops as before.** A place is known by its file, its code, and its text. So one written later stops, and so does one whose text changes, or whose file is moved or renamed, until it is settled or put off in turn. A formatter that only lays the code out anew changes none of the three: blanks, commas, parentheses, and the kind of quotation marks [do not count](./docs/commands.md#places-that-are-put-off), inside a string either.
- **How to settle it later.** `intlify status --deferred` lists the places, and those of one file with `--path`. Settle it in the source like any other, and run `intlify registry update`, which takes it out of the record. Settle a statement as a whole: of several values in one text, only the first is listed, and the next one stops as soon as that is settled.
- **How many are left.** A command that reads the sources says so, and a production build in its log, unless something else than a diagnostic stops it: `Deferred: 1366 places in 124 files are not settled yet`.

The record is `.intlify/deferred/places.jsonl`, a file to commit with the sources. Git merges it with that of another branch as `.intlify/deferred/.gitattributes` tells it to. To undo what was put off, put the record back as it was.

### Commands, the configuration, and diagnostics

Each of these commands takes `--help`, which shows what it takes, with examples, and `--json`, which makes what it writes one JSON document. [docs/commands.md](./docs/commands.md) describes the options they all take, what a command writes, its JSON documents, and each `reason` and exit code; [docs/configuration.md](./docs/configuration.md) describes the configuration file; [docs/functions.md](./docs/functions.md) lists each function a message may use, with its options and their values; and [docs/diagnostics.md](./docs/diagnostics.md) lists each diagnostic, what it means, and how to fix it.

### What Intlify follows

Text a reader sees either becomes a message, or is kept as written with a mark that says why. Each of these checks finds what the ones before it cannot:

| What it looks at | Who says it | What it stops |
| --- | --- | --- |
| [Each value written where Intlify knows text is shown](#where-text-is-shown), such as `textContent`, `innerHTML`, `document.title`, or `alert()` | The commands, the dev server, a build | All of them, where it is written |
| [Every other string of the source files](#strings-nothing-decides-about), since only its author knows whether a reader sees it, but for one that reads as a name, such as `'user-id'`; of a string that is markup, each text in it | The commands, the dev server, a build | `intlify status --check` and a production build |
| [Text outside the source files](#text-outside-the-source-files): in an HTML page, or in a module Intlify does not read | The commands for `index.html`; the dev server and a build for all of it | `intlify status --check` for `index.html`; a production build for all of it |
| [What a page shows while it runs](#checking-the-running-page), such as what a server answers or a library writes | A page of the dev server, in its console and in the server's log | Nothing; a test can ask for it |

So write UI text with `intent()`, and keep text that must not be translated, such as a brand name or what the user typed, with `noIntent(value, reason)`. `intlify status --kept` lists the text kept as written, with the reasons. What is neither yet stops as the table says, unless it is [put off](#putting-off-what-is-not-settled).

Many examples from here on show statements without the function they belong in: at the top of a file, one that shows a message stops the build, as [Files and Localizers](#files-and-localizers) describes.

#### Where text is shown

| Written to | `intent()`, `noIntent()`, or what holds no letter | A string literal | Anything else |
| --- | --- | --- | --- |
| `textContent` or `innerText` | Shown | Localized as it is, on an element Intlify follows; stops on any other | Stops (`sink-value-dynamic`) |
| `ariaLabel`, `title`, `placeholder`, or `alt` of an element, or `aria-label`, `title`, `placeholder`, or `alt` with `setAttribute()` | Shown | The same | Stops (`attribute-value-dynamic`) |
| `innerHTML`, `outerHTML`, `insertAdjacentHTML()`, `document.write()`, or `document.writeln()`, `innerHTML` and `outerHTML` with `+=` too | Shown | [Read as markup](#markup-the-code-writes): stops at each text in it (`markup-text`) | Stops (`text-unfollowed`) |
| Any other place Intlify knows text is shown | Shown | Stops (`text-unfollowed`) | Stops (`text-unfollowed`) |
| Any of the others with `+=`, `\|\|=`, or another operator, which builds the text from pieces | Stops (`sink-compound-assignment`), but for what holds no letter | Stops | Stops |

- **The first column** also holds `intentNodes()`, and a value read from a `const` or an object literal that holds one of them, or from a function that returns one. What holds no letter is a string such as `''`, `' '`, `'×'`, or `'12:30'`, and a number, which read the same in every locale; a symbol to choose for each, such as an arrow, is a message as `intent('→')`. It is in the column only where it is written: a `const` that holds one, or a function that may return one, gives `noIntent('', 'Nothing to say')` in its place. A condition, a `||`, or a `??` is read branch by branch, each as its own column says.
- **An element Intlify follows** is one from `document.querySelector()`, `document.getElementById()`, or `document.createElement()`, written to directly or through a `const`, in the function that found or made it. A literal written to an element it cannot follow stops: in another function, such as an event listener (`receiver-captured`), through a `let` or `var` declared with it (`receiver-binding-unsupported`), after code that may have changed it, such as a call it was passed to (`receiver-evidence-invalidated`), or on any other element, such as `document.body`, one of a list, or a parameter (`receiver-unproven`). Write the text there with `intent()`.
- **Any other place** is `outerText`, `insertAdjacentText()`, `document.createTextNode()`, `new Text()`, `document.title`, `alert()`, `confirm()`, and `prompt()`, with the answer it offers; `aria-description`, `aria-placeholder`, `aria-roledescription`, and `aria-valuetext`, by property or with `setAttribute()`; and an attribute set in a way Intlify does not localize: with an optional call (`?.`), spelled in another case, with more arguments than two, or with `setAttributeNS()`. A global counts too when it is named through `window`, `globalThis`, `self`, `parent`, or `top`, or through a `const` that holds the document.
- **`append()`, `prepend()`, `before()`, `after()`, `replaceWith()`, and `replaceChildren()`** stop at an argument that is text as it is spelled: a literal, a template, a string another value is added to, or a condition that may give one (`text-unfollowed`). A name or a call, which may give an element, is not read as text there, nor is an `append()` with two or three arguments of something that is no node found through the document, as `FormData` and `URLSearchParams` have, or a function of these names of an import, such as a library's `A.prepend()`. A string literal or a template in one of these is asked about, as below.
- **`ariaLabel`, `title`, `placeholder`, and `alt` of something with no known origin**, such as a parameter or `this.el`, or of what is no element, such as a `dataset` or the document, are not read, since objects that are no elements have these names too, such as a book's `title`. A string literal written there is asked about, as below, but for one written to a `dataset`.

A parameter is a value computed at run time, so a function that writes text it is given, such as `setText(element, text)`, stops where it writes it. Write the message in the function, with the values it takes as parameters. Where its callers localize the text, put it into the element with `element.replaceChildren(text)` or `element.append(text)`, which take a name as it is, rather than keep whatever they give with `noIntent(text, reason)`: the page then still [names a text no caller localized](#checking-the-running-page). An attribute has no such call: return the element, and have each caller write it, such as `iconButton().ariaLabel = intent('Close')`.

Where a string is localized as it is and the same text is kept elsewhere, the commands say so (`text-kept-elsewhere`), as a brand name kept in one place is easily missed in another.

#### Markup the code writes

Markup is read as the browser reads it, with each value in its place. Each text a reader sees in it stops where it is written, and so does the value of each attribute a reader is told, such as `title`, `alt`, `placeholder`, or `aria-label` (`markup-text`). Write each with `intent()` in its place:

```ts
view.innerHTML = `
  <h1>${intent('Drafts')}</h1>
  <p>${intent('{$name} has {$count :number} drafts', { name: escapeHtml(user.name), count })}</p>
  <button id="add" title="${intent('Add a draft')}">+</button>
  <hr>`
```

- **A text** is all of what is read as one: `You have ${count} items` is one message with a parameter, and so are the words around a link or another element within a sentence, with its tags. Markup holds no nodes, so leave the element around such a text empty, and put in what [`intentNodes()`](#links-inside-a-sentence) returns with `replaceChildren()`.
- **A value** that nothing says is localized, such as `user.name`, or `rows` that another function made of markup, may hold text. One that stands by itself stops the whole write, once, at the first of them (`markup-value`). Write UI text with `intent()` where it is made. For any other value, put `noIntent(markup, reason)` around all of the markup once.
- **`noIntent()` around markup** decides about the values in it, and not about its text: each text written in it is still named (`markup-text-undecided`), and a production build stops while one remains. Keep a text that must not be translated with `noIntent(text, reason)` in its place, as in `` `<b>${noIntent('Intlify', 'Brand')}</b>` ``, or mark its element with `translate="no"`.
- **A condition** in a `${…}` is read once with each of its sides, and not in every combination with another. So put `translate="no"` on an element for good, or in the side that holds its text: where one condition gives the mark and another the text, the text may be taken for kept though it is shown without the mark too. [`intlify status --kept`](./docs/commands.md#the-text-kept-as-written) lists each that is.
- **Markup kept anywhere else**, such as what a function returns or a `const` holds, has each text in it named in the same way. Markup without text, such as `<div class="card"></div>`, is not asked about. What makes a string markup is an element written in it, with its end tag or an attribute, such as `<b>Save</b>`: one that only has something in angle brackets, such as `'Usage: copy <from> <to>'`, is [asked about](#strings-nothing-decides-about) as a whole.

`intent()` gives text, and what is written there is markup: a value is put in as it is, so escape what a user wrote as before, and `<` and `&` in a translation are read as markup too.

### Strings nothing decides about

Whether a reader sees a string kept in an array, returned from a function, or given to a library or to a message as a value, only its author knows. So Intlify asks: `intlify registry update`, `intlify status`, the dev server, and a build warn of each string literal and each template that holds a letter and that nothing decides about (`text-undecided`), unless it [reads as a name](#strings-that-read-as-names), and `intlify status --check` and a production build stop while one remains. Decide about each:

- A reader sees it: write it with `intent()`, as one message.
- A reader sees it, and it stays as written: write it with `noIntent(text, reason)` where it is shown.
- No reader sees it: say so with an annotation on the line before the statement that holds it. A class field, a default value, and an arrow function without braces have no statement of their own: write it with `noIntent(value, reason)` there.

```ts
/* @intlify { "noIntent": "The names of keys" } */
const CLOSING_KEYS = ['Enter', 'Escape']

export class Upload {
  method: 'POST' | 'PUT' = noIntent('POST', 'An HTTP method')
}

export function statusLabel(state: 'saving' | 'saved'): string {
  return state === 'saving' ? intent('Saving…') : intent('Saved')
}
```

A string given to a message as a value, such as `'Date'` in `intent('Sort by {$field}', { field: 'Date' })`, stays as written while the text around it is translated. Write a message for each, or one that [chooses its text by the value](#text-chosen-by-a-value), since a translation may word the whole differently; `intent('Date')` as the value translates it on its own.

An annotation with `noIntent` keeps every string of the statement's own, and none inside a function, a class, or a block that the statement holds; one with no string to keep is reported (`metadata-keeps-nothing`). An `intent()` in the statement is still a message. Its value is the reason, for whoever reads the code next. It does not keep text the statement itself shows, such as one written to `textContent`: use `noIntent()` there (`metadata-keeps-message`).

A string is not asked about where it is never text a reader sees:

| Where | Which |
| --- | --- |
| The name of a module, a directive, a type | `import page from './page'`, `import()`, `require()`, a call under `import.meta`, such as `import.meta.glob('./pages/*.ts')`, and `type State = 'idle' \| 'busy'` |
| What a value is compared with, searched for, or split at | `===`, `!==`, `<`, `>=` and their kin, `case`, `in`, `includes()`, `startsWith()`, `endsWith()`, `indexOf()`, `lastIndexOf()`, `search()`, `localeCompare()`, `match()`, `matchAll()`, `test()`, `split()`, and the first argument of `replace()` and `replaceAll()` |
| What is only searched | What the first seven of these methods are called on, such as `['admin', 'owner'].includes(role)` |
| A key | `{ 'some-key': 1 }`, `map['some-key']`, and the first argument of `get()`, `has()`, `delete()`, `set()`, `getItem()`, `setItem()`, `removeItem()`, and of the `append()` of a `new FormData()`, a `new URLSearchParams()`, or a `new Headers()`, of a variable declared with one, or of `searchParams` or `headers` |
| A selector, a tag, the name of an event or an element, a place in one | `querySelector()`, `querySelectorAll()`, `closest()`, `matches()`, `getElementById()`, `getElementsByClassName()` and its kin, `createElement()`, `createElementNS()`, `attachShadow()`, and the first argument of `addEventListener()`, `removeEventListener()`, `new Event()`, `new KeyboardEvent()` and its kin, `customElements.define()`, `customElements.whenDefined()`, and `insertAdjacentElement()` and its kin |
| A class, an attribute's name, and the value of one that holds no text | `classList.add()` and its kin, `getAttribute()`, `hasAttribute()`, `removeAttribute()`, `toggleAttribute()`, and `setAttribute()` of `action`, `class`, `d`, `dir`, `for`, `href`, `id`, `lang`, `method`, `name`, `points`, `rel`, `role`, `sandbox`, `src`, `srcset`, `style`, `target`, `transform`, `type`, a `data-` attribute, or an `aria-` attribute that is no text, such as `aria-expanded` |
| A property that holds no text | The properties of those names but `d`, `points` and `transform`, with `className` and `htmlFor`, and each of a `style` and a `dataset`, with `setProperty()`, `getPropertyValue()`, and `removeProperty()` |
| A URL, and how to load it | `fetch()`, `open()`, `location.assign()`, `new URL()`, `new URLSearchParams()`, `new Request()`, `new Headers()`, `new WebSocket()`, `new EventSource()`, `new Worker()`, `new SharedWorker()`, and `navigator.serviceWorker.register()` |
| A locale or a format | `Intl`, `toLocaleString()`, `toLocaleUpperCase()` and their kin, `new RegExp()`, `new Date()`, and a function of `intlify/runtime`, such as `createLocalizer()` |
| What only a developer reads | `console.log()` and its kin, `new Error()` and its kin, and `new DOMException()`. Where the page shows an error's `message`, write that with `intent()` too: `new Error(intent('Choose a page first'))` |

`super()` in a class that extends one of these is read as `new` of it is, so the first argument of one in a class that extends `CustomEvent` is the name of an event.

Such a place takes no text in anything the value written there is made of, such as an object, an array, the branches of a condition, or the parts of a template. What only leads to that value is asked about like any other string: what another call is given there, such as `'Delete it?'` in `await ask('Delete it?') === 'yes'`, and the code of a function.

These are all of them. A string anywhere else is asked about unless it reads as a name, even one you can tell no reader sees, such as the `'Enter'` of `['Enter', 'Escape']` or the `'1px solid'` of `{ border: '1px solid' }`.

#### Strings that read as names

Most strings of a program are names, such as a mode, a key, a class, a color, or a path, and Intlify does not ask about one that reads as such, wherever it is: it is in ASCII, with no space and no tag in it, and no capital begins it, not even after a `(`, a `[`, or a `*`. So it asks about none of `'done'`, `'user-id'`, `'#fff'`, `'./logo.svg'`, and `` `user-${id}` ``, the values of a template left out, and about each of `'Done'`, `'(None)'`, `'add item'`, `'été'`, and `'<unknown>'`.

A few such strings are text all the same, such as `'none'`, `'loading...'`, or `'3D'`. `intlify status` counts those it did not ask about, and `intlify status --unasked` lists them with their places. Read that list when a project starts with Intlify, and write what a reader sees with `intent()`: until then it is shown as written in every locale, and only [the running page](#checking-the-running-page) names it. Where Intlify [knows text is shown](#where-text-is-shown), it does not matter how a string reads: `save.textContent = 'save'` is a message.

A project that decides about its strings another way turns this off with [`textCheck`](./docs/configuration.md#asking-about-every-string). What stops where it is shown still stops.

### Text outside the source files

Intlify reads the source files under `src`, and nothing else becomes a message. It looks at what a build serves and bundles beside them, though, so that no text there is left as written without a word:

- **HTML pages.** The text of `index.html`, its `<title>` included, and of each other page a build serves, and the value of each attribute of theirs a reader is told, where either holds a letter: one HTML lists as translatable, such as `alt`, `placeholder`, `title`, the `label` of an `option`, the `value` of a button, or the `content` of a `meta` description, and an `aria-` attribute that holds text, such as `aria-label` (`page-text`). Write UI text from code instead, such as `document.title = intent('Inbox')`, and mark an element whose text stays the same in every locale, such as a language's own name in a language switcher, with `translate="no"`. An element in it marked `translate="yes"` is checked again. A page that is there and cannot be read, such as one larger than 1 MiB, one that is not UTF-8 text, or a link that leads out of the project, is warned of as such (`page-unread`).
- **Modules.** A module of the project a build bundles that Intlify does not read: one outside `src`, one in a hidden directory, one written in a page between the tags of a `<script type="module">`, a `.tsx`, `.jsx`, `.cts`, or `.cjs` file, or one the configuration [excludes](./docs/configuration.md#files-that-are-no-source-files) (`module-unread`). Move it, or the text in it, into a source file.

No check tells of the text in a stylesheet's `content`, a web app manifest, or, in a page and in markup the code writes, a `data-` attribute, an event attribute such as `onclick`, `srcdoc`, a `style`, a field's `value`, or an attribute HTML does not list, such as the `label` of `<sl-input label="Email">`; in a script of a page that is no module, a file in `public/`, or one imported with `?raw` or `?url`; in a file of another kind that a plugin makes a module of, such as a `.vue` file; or in a module of a dependency, in `node_modules`, or outside the directory of the project: look for UI text there yourself. No command reads a JSON file either. What one holds is a value computed at run time where the code shows it: it stops at `textContent`, as any other does, but `append()` takes it without a word. Write UI text in a source file rather than in one.

### Checking the running page

The source does not show all that a page ends up holding, such as what a server answers, what a library writes, or the text of an error. So each page of the dev server checks itself while it runs. It compares what a reader sees or is told, which is the text of its elements, its title, and the attributes `page-text` warns of, with what `intent()`, `intentNodes()`, and `noIntent()` gave it, and names each other text once, whatever numbers are in it, in its console and in the dev server's log:

```text
[intlify] 1 text(s) on / in ja did not pass through Intlify, so they show as written in every locale
  fix: Write UI text with `intent()`; pass a value that stays as written through `noIntent(value, reason)` where it is shown, and mark an element another library fills with `translate="no"`.
    p#status  'Card declined'
```

It names a text once it has been there as it is for a quarter of a second, or when the page is left, so an answer that is streamed is named when it stops, or once it is past about 320 characters. What the page's HTML file holds is named as the page starts, even where the module it loads replaces it at once, though a script that does not wait for the page to be read, such as one marked `async`, may do so before the check starts. Of the texts in places that are alike, such as the rows of a table, the parts of an answer that are appended one by one, or what a search says as each letter is typed, it names the first 20, and says so at the last of them. Mend what it names, and load the page again to see what is left. It changes nothing a reader sees and stops nothing, and a production build is the same with it and without it.

- It checks what the page has shown. Open each page, and each state of it that shows text of its own, such as an error.
- Open the page in a locale other than the source's. There, a text written past Intlify differs from every translation; in the source locale, one that is the same as a message's text is not told from it.
- A string kept by an annotation is one no reader sees, so it is named where the page shows it, unless it is there in markup that `noIntent()` keeps, all the texts of which count as kept. An attribute no reader is told, such as the `value` of an `<option>`, does not.
- Texts are compared letter for letter, wherever the page shows them, so one of its own that is the same as a text Intlify gave elsewhere, such as a word in HTML that `noIntent()` keeps, is not named. One the code changes after Intlify gave it, as `toUpperCase()` does, or takes apart, as a search that marks the words it finds does, is named too: leave that to CSS, or pass what is shown through `noIntent(text, reason)`. One joined from texts Intlify gave is not named, so a word spelled from letters that `noIntent()` keeps one by one is missed. HTML that comes in parts, as an answer may, is to go through `noIntent()` whole each time it is set, since a part may start in a tag. Once Intlify gave a text in which a start tag is cut off, or a `<title>` or an `<xmp>` is not closed, such as a part of an answer or `Each page needs a <title>`, a text with a tag in it, such as `title="<Back"`, is not named in an attribute or in one of those elements.
- A text that is [put off](#putting-off-what-is-not-settled) is not named where the page shows it as the source writes it, alone, around a number, or joined to others. One that shows a value as well, such as a name, is, since what that value holds is not known before the page runs. A letter that is put off by itself may end a word, as the `s` of a plural does, but is taken for no other part of a longer one; a character of a script without capitals, such as Chinese, may be any part of a text. A test, as below, is told of what is put off too.
- A text that code writes and that is gone within a quarter of a second, such as a `Loading…` that an answer replaces at once, is not named. Nor is one that is there only while a script keeps the page busy, such as an `Exporting…`, since the check cannot run then. One that changes several times a second, such as `⠋ Connecting…` whose sign turns, may not be named until it stops or the page is left. After the check has read what changed, it rests for up to ten times as long as that took, and for a second at most, and may miss a text that comes or goes in that time too. Of the lines with a value in them, it knows the last 130,000: one that the page shows again after so many others is named.
- It knows only what Intlify gave on the page itself. A text that a worker localized and sent to the page is named, until the page passes it through `noIntent(text, reason)` where it shows it. So is each text of a page that a server drew, localized or not: turn the check off for such a project with `devCheck: false`, and ask in a test, as below, once the page's own code has drawn the same.
- Only a page whose HTML the dev server serves checks itself. One that another server draws, which has nothing but its scripts from the dev server, does not: ask in a test, as below.
- What an element marked `translate="no"` holds, what a reader types or edits, a text without a letter, such as `×` or `12:30`, what a closed shadow root holds, what the page writes into a frame, what Vite and `vite-plugin-checker` show over the page, and what is not part of it, such as a notification or a drawing on a canvas, are not checked. So leave an element that code writes to, such as the `<title>`, empty in `index.html` instead of marking it. What a reader wrote in a `contenteditable` element is checked like any other text once that can be edited no more, as while it is sent: mark the element `translate="no"` for that time.
- On the dev server, a file that uses `noIntent()` imports what the check needs. Where the page starts a worker or a service worker from the path of such a file, start it as a module: `navigator.serviceWorker.register('/src/sw.js', { type: 'module' })`.
- Where the page's Content Security Policy lists the Trusted Types policies it allows, add `intlify` to them on the dev server. Through it the check reads the character references, such as `&hellip;`, of a value kept by `noIntent()` that is HTML, in an element the page never shows. Without it, a text written with one may be named. HTML that a policy of the page makes is kept as the policy gives it: `noIntent(policy.createHTML(answer), reason)`, in TypeScript with the cast to `string` that `innerHTML` asks for.

A test asks the same with `unlocalizedText()` from `intlify/dev`, in the page it runs on, wherever the dev server serves that page, as it does in Vitest's browser mode:

```ts
import { unlocalizedText } from 'intlify/dev'

test('all the text of the page passes through Intlify', async () => {
  await changeLocale('ja')
  expect(unlocalizedText({ locale: 'ja' })).toEqual([])
})
```

`locale` names the locale the page shows now, so that a text left from the one it showed before is found too, unless `noIntent()` kept it joined to another. A value that is the same as a message of that locale, such as a folder a reader named `Inbox`, is taken for one where `noIntent()` keeps it, alone or in a line in which a message showed it beside other values: mark the element that shows it `translate="no"`. A message with no translation yet passes through Intlify as well, and shows its source text: `intlify status --check` tells of that one. Each item holds the `text`, the `element` it is in, as a selector, and the `attribute` that holds it, or `null` for the element's own text. What comes after `#shadow-root` in a selector is in the shadow root of the element before it. A test that drives a browser from outside, as Playwright does, opens the page on the dev server and has it import the module, in a string, since a test runner may rewrite an `import()` it runs:

```ts
const texts = await page.evaluate(
  "import('/@id/intlify/dev').then(dev => dev.unlocalizedText({ locale: 'ja' }))"
)
```

Vite's `base`, when it has one, comes before `/@id/`, and so does the dev server's address, such as `http://localhost:5173`, on a page that another server draws. With Vite's `experimental.bundledDev`, the dev server serves no module on its own: have a module of the page import `intlify/dev`, and hand `unlocalizedText` to the test, as a property of `globalThis` does.

### Saying what a message is for

Where the text alone does not tell a translator enough, say the rest in an annotation: a block comment that starts with `@intlify` and holds one JSON object, on the line before the statement that declares the message.

```ts
/* @intlify { "description": "How many messages the inbox holds" } */
const inboxCount = mf2`{$count :number} messages`

export function render(count: number): string {
  const save = document.querySelector('#save')!
  /* @intlify { "description": "Button that stores the draft" } */
  save.textContent = 'Save'
  /* @intlify { "description": "Title of the page that lists the messages" } */
  document.title = intent('Inbox')
  return intent(inboxCount, { count })
}
```

The message's item in the work set shows it as its `description`. The statement has to declare exactly one message: an `mf2` declaration, one text written to an element, or one `intent()` with its text in it. A message inside a function or a block that the statement holds is not its own, so annotate the innermost statement, such as the `return` inside a function. An arrow function without braces, such as `() => intent('Inbox')`, has none: declare its text with `mf2`, and annotate that. An annotation anywhere else, such as at the end of another statement's line, one that is not a JSON object, and `@intlify` in a line comment or in a documentation comment (`/** … */`) stop the update and the build, each with a code that starts with `metadata-` ([the diagnostics](./docs/diagnostics.md#diagnostics) list them). A description is a part of its message: once one is added or changed, the message's translations are stale, and `intlify sync` asks for them again, each with the `previous` one.

### What a project keeps

| Path | What it is | Commit it |
| --- | --- | --- |
| `intlify.config.json` | The configuration | Yes |
| `.intlify/registry/` | The identity registry: each message's ID, and copies of the sources it was updated from | Yes |
| `.intlify/store/` | The imported translations, one file for each locale | Yes |
| `.intlify/deferred/` | The places that are [put off](#putting-off-what-is-not-settled), once there are any | Yes |
| `.intlify/work-set.json` | The work set `intlify sync` writes; `intlify import` removes it once it imports a translation from it | No: name it in `.gitignore` |

The registry holds a copy of each source, with a `|` before each line and at every 64 bytes of a long one. That tells the two apart for Git, which would otherwise take a new copy for the place a source was moved to, and merge into it what another branch changed. Every command stops where a tool rewrote a copy. Keep Git from converting line endings, as it does on Windows by default, with two lines in `.gitattributes`:

```text
* text=auto eol=lf
.intlify/** -text
```

The first is for the sources themselves, where a message written over several lines asks for a choice once its line endings change. Have a formatter leave `.intlify/` alone as well. It breaks nothing by laying out the JSON files its own way, but the next update that changes something writes them the way they were.

An update takes effect in one step: one that is stopped halfway leaves the registry as it was or as updated. It may also leave a directory `.intlify/registry/pending`, which belongs to the registry until the next update clears it. Of two commands that update the registry at the same time, one writes nothing, and says to run it again.

Two branches that each change UI text conflict in `.intlify/`, whose files cannot be merged by hand. Take all of it from one side, but for what is [put off](#putting-off-what-is-not-settled), which Git merges itself. Settle the conflicts of the sources, and update:

```sh
git restore --source=HEAD --staged --worktree --ignore-unmerged .intlify ":(exclude).intlify/deferred"
intlify registry update
git add .intlify
```

`HEAD` is the side the merge started from, and `MERGE_HEAD` the other; once the merge is committed, they are `HEAD^1` and `HEAD^2`. Git warns of a copy in `.intlify/registry/sources` that `HEAD` does not have: remove it, or leave it for a later update to remove. A message only the side left out had gets a new ID, so `intlify sync` asks for its translation again, which that side still has: `git show MERGE_HEAD:./.intlify/store/ja.json` shows its translations into Japanese.

Where that side revised the translation of a message both have, nothing says so, and the one of `HEAD` stays. `git diff HEAD...MERGE_HEAD -- .intlify/store` shows what that side changed since the two parted, with the ID of each message, which `intlify status --json` holds with its place. To keep one, revise it here too, with `intlify sync --revise <PLACE>` and `intlify import`.

## A small application

One page that shows a count, a price, a date, and a sentence with a link, in English and Japanese. `index.html` keeps its title, a brand name, as written:

```html
<!doctype html>
<html lang="en">
  <head>
    <meta charset="utf-8" />
    <title translate="no">Acme Mail</title>
  </head>
  <body>
    <h1 id="inbox"></h1>
    <p id="plan"></p>
    <p id="backup"></p>
    <p id="help"></p>
    <script type="module" src="/src/main.ts"></script>
  </body>
</html>
```

`src/page.ts` writes each text with a message: the count chooses its form with `.match`, the price is an `Amount`, the date of the backup is the server's, which keeps its days in UTC, and the link is an element of the sentence:

```ts
import { intent, mf2 } from 'intlify'
import { intentNodes } from 'intlify/dom'

import type { Amount } from 'intlify'

const inboxCount = mf2`.input {$count :number}
.match $count
0 {{No messages}}
one {{{$count} message}}
* {{{$count} messages}}`

const helpLine = mf2`Read the {#link}guide{/link} before you start.`

export function render(count: number, price: Amount, backedUp: Date): void {
  const inbox = document.querySelector('#inbox')!
  const plan = document.querySelector('#plan')!
  const backup = document.querySelector('#backup')!
  const help = document.querySelector('#help')!
  const guide = document.createElement('a')
  guide.href = '/guide'

  inbox.textContent = intent(inboxCount, { count })
  plan.textContent = intent('Your plan costs {$price :currency} a month.', { price })
  // The day of the backup on the server, which keeps its days in UTC.
  backup.textContent = intent('Last backup: {$when :date length=long timeZone=UTC}', {
    when: backedUp
  })
  help.replaceChildren(intentNodes(helpLine, { link: () => guide }))
}
```

`src/main.ts`, the entry module, chooses the locale, sets the document's language, and waits for the locale's module with a top-level `await` before it renders. No reader sees the currency code in it, so an annotation says that it stays as written:

```ts
import { createLocalizer } from 'intlify/runtime'

import * as page from './page'

const requested = ['en', 'ja']
const asked = new URLSearchParams(location.search).get('locale')
const locale = asked !== null && requested.includes(asked) ? asked : 'en'
document.documentElement.lang = locale

const localizer = await createLocalizer({ locale })
/* @intlify { "noIntent": "A currency code" } */
localizer
  .instantiate(page)
  .render(3, { value: 12, currency: 'USD' }, new Date(Date.UTC(2026, 11, 20, 23, 30)))
```

`intlify init` names nothing to settle here. The four Japanese items `intlify sync` then writes are filled in, in their order, with:

```text
.input {$count :number}
.match $count
0 {{メッセージはありません}}
* {{{$count} 件のメッセージ}}

始める前に{#link}ガイド{/link}を読んでください。

月額 {$price :currency} のプランです。

最終バックアップ: {$when :date length=long timeZone=UTC}
```

Once `intlify import` takes them, a build shows `3 messages`, `Your plan costs $12.00 a month.`, `Last backup: December 20, 2026`, and `Read the guide before you start.` in English, and `3 件のメッセージ`, `月額 $12.00 のプランです。`, `最終バックアップ: 2026年12月20日`, and `始める前にガイドを読んでください。` with `?locale=ja`, `guide` and `ガイド` each in the link. Each value stands between U+2068 and U+2069, which no reader sees and which keep its direction apart from the text's, so a test that reads the page takes them out before it compares. The backup, at 23:30 UTC, is on December 20 wherever the page is read.

## Numbers and plural forms

A message formats a number when its placeholder is annotated with `:number` or `:integer`, and chooses a form by count with `.match`:

```ts
import { intent, mf2 } from 'intlify'

const inboxCount = mf2`.input {$count :number}
.match $count
0 {{No messages}}
one {{{$count} message}}
* {{{$count} messages}}`

inbox.textContent = intent(inboxCount, { count })
```

The source message decides what each parameter takes. A placeholder the message formats with `:number` or `:integer` takes a finite `number`, one it formats with `:string` takes a string, and one it leaves unannotated takes either and writes it by its type: a string as it is, and a number in the locale's digits, without grouping. A translation keeps those kinds but chooses its own forms; Russian, for example, adds `few` and `many`. Numbers are written, and forms chosen, with the browser's `Intl.NumberFormat` and `Intl.PluralRules` for the locale the message is written in. Each is created the first time a message uses it, and the modules of every locale share it. That locale has to be one `Intl` accepts, such as `en` or `en-x-demo` but not `x-demo`; the build stops at a message that may format a number in a locale it would refuse, which includes one with a placeholder left unannotated.

A translation is a message of its own with its source's parameters, and need not repeat the source's `.input` or `.match`. Japanese, which has no `one` form, can write the count in one pattern, `{$count :number} 件のメッセージ`, or keep only the case for zero:

```text
.input {$count :number}
.match $count
0 {{メッセージはありません}}
* {{{$count} 件のメッセージ}}
```

A `.match` in a translation needs its selector declared with a function, by `.input` as above or by `.local`, as in any message; `intlify import` refuses one that is not (`missing-selector-annotation`). A placeholder is formatted as the translation annotates it, so a count written `{$count}`, neither annotated nor declared with `:number`, is not grouped.

Since a number given for an unannotated placeholder is not grouped, a year or an identifier keeps its digits together in every locale, such as `2026` rather than `2,026`; only the locale's digits and decimal separator apply. It is rounded to three fraction digits, as `Intl` rounds unless told otherwise, so write a coordinate as `{$lat :number maximumFractionDigits=6 useGrouping=never}`. Annotate a count that should be grouped with `:number` or `:integer`:

```ts
const copyright = mf2`© {$year}`
footer.textContent = intent(copyright, { year: 2026 })

const downloads = mf2`{$count :number} downloads`
total.textContent = intent(downloads, { count: 12345 })
```

`:integer` rounds a value to the nearest integer before it formats it or selects by it, taking a value halfway between two integers away from zero, as `:number` rounds by default: `2.5` reads as `3` and selects the variant for 3, and `-2.5` reads as `-3`. A negative value that rounds to zero, such as `-0.1`, reads as `0`, not `-0`.

A literal works as an operand too: `{42 :number}` formats the number 42, and `{|a b|}` the text `a b`. A number literal a numeric function cannot read, such as `{|horse| :number}`, stops the build. Attributes, such as `{$name @translate=no}`, never change the text.

An option may take its value from a variable, a parameter as in `{$amount :number minimumFractionDigits=$digits}` or a declaration such as `.input {$digits :integer}`, except `select`, which takes only a literal. A declaration an option reads is evaluated only when the expression's own value has not failed. The variable's value has to be one the option takes: a whole number in range, or one written as digits, for a digit option, and one of the option's keywords otherwise. Any other value is reported as a `bad-option` failure, as [When a value fails](#when-a-value-fails) describes, and the option is left out while the rest of the expression formats; `undefined` is reported as an `unresolved-variable` failure first. An expression that says nothing without the option fails as a whole: an `:offset`, and a `:currency` given a number. Formats for such options are created when a call needs them and kept in a cache of at most 256, shared by every module.

An option MF2 does not define for the function, such as `foo` in `{$count :number foo=bar}`, stops the build, though the identity operations take the message. MF2 lets an implementation ignore such an option; Intlify refuses it, so a message that writes an option a later version of MF2 adds builds only once Intlify supports that option.

A placeholder is isolated with U+2068 and U+2069, unless `u:dir` names a direction: `{$name :string u:dir=rtl}` isolates the name as right to left.

## Text chosen by a value

`:string` chooses a variant by the value's text, in NFC, with the catch-all for any other:

```ts
const memberRole = mf2`.input {$role :string}
.match $role
admin {{{$name} manages this workspace.}}
member {{{$name} is a member.}}
* {{{$name} is a guest.}}`

member.textContent = intent(memberRole, { name, role })
```

A translation may choose by other keys, or not choose at all, but `:string` stays: a parameter the source formats as text takes no numeric function, and one it formats as a number takes no `:string`. A parameter the source leaves unannotated may take either; `intlify import` takes a translation that formats it as a number, and warns, since a call may give it text. The build checks the Store's translations again, as a Store can be edited by hand: it stops at one `intlify import` would refuse, and gives the same warning, as [the warnings](./docs/diagnostics.md#warnings) describe.

## Percents, offsets, and amounts

`:percent` writes a number a hundred times over, as a percent, and selects by plural rules on that value: `{$discount :percent}` writes `0.15` as `15%`, with no fraction digits unless an option asks for them. `:offset` adds or subtracts a small integer, `add` or `subtract`, exactly one of them, before it formats and selects; it counts the others besides one named person:

```ts
const viewers = mf2`.input {$count :integer}
.local $others = {$count :offset subtract=1}
.match $count $others
0 * {{No one is viewing this invoice.}}
1 * {{{$name} is viewing this invoice.}}
* one {{{$name} and {$others} other person are viewing this invoice.}}
* * {{{$name} and {$others} other people are viewing this invoice.}}`
```

`:currency` writes money. Without a `currency` option it takes an `Amount`, a plain object with a finite `value` and a three-letter `currency`, which the binding reads once; with one, such as `currency=EUR` or `currency=$code`, it takes a number. It does not select, and `currencyDisplay=never` is not supported. `fractionDigits` sets how many fraction digits it writes, or leaves them to the currency with `auto`:

```ts
import type { Amount } from 'intlify'

/* @intlify { "noIntent": "A currency code" } */
const price: Amount = { value: 1234.5, currency: 'USD' }
total.textContent = intent('Price: {$price :currency}', { price })
```

A translation keeps the function its source gives each of these parameters, and the options that fix what a value means: the amount `:offset` adds or subtracts, and the currency of `:currency`. `intlify import` refuses a translation that changes one of them, or leaves it out where the source reads the parameter only with it: `Total: {$total :currency currency=EUR}` is `合計: {$total :currency currency=EUR}` in Japanese, and `Price: {$price :currency}`, whose `Amount` brings the currency, `価格: {$price :currency}`, or `価格: {$price}`, which shows the same. Where the source also reads the parameter as it is, as `viewers` reads `$count` beside `$others`, the import cannot tell which of the two a translation means to show.

`:number`, `:percent`, and `:currency` also take `roundingMode`, `roundingPriority`, `trailingZeroDisplay`, and, but for `:percent`, `roundingIncrement`. A rounding increment rounds to one number of fraction digits, so the build stops where it is written with significant digits or two numbers of fraction digits. An engine too old to know an option ignores it instead of refusing it: each call through that format then reports an `unsupported-operation` failure, and the value is written as the engine writes it.

## Dates and times

`:date`, `:time`, and `:datetime` write a date, a time, or both, with the browser's `Intl.DateTimeFormat`:

```ts
deadline.textContent = intent('Due {$due :date length=long}', { due: '2026-12-24' })
changed.textContent = intent('Updated {$when :datetime}', { when: new Date() })
```

A parameter they format takes a `DateTime`: a `Date`, which is an instant; a string as MessageFormat 2 writes a date or a date and time, such as `2026-12-24`, `2026-12-24T09:30:00`, or `2026-12-24T09:30:00+09:00`; or, where the browser has `Temporal`, a `Temporal.Instant`, `ZonedDateTime`, `PlainDateTime`, `PlainDate`, or `PlainTime`. The binding reads each once. A number is not one, since it does not say whether it counts seconds or milliseconds, and neither is a value of a `Temporal` polyfill. A page passes such an `Instant` as a `Date`, such as `new Date(instant.epochMilliseconds)`, and a `ZonedDateTime` too where its instant must be exact, with its time zone as a `timeZone` option if the message needs it. It passes a `PlainDateTime`, a `PlainDate`, or a `ZonedDateTime` whose offset is whole minutes, of the years 1 to 9999, as the string its `toString` writes with `{ calendarName: 'never', smallestUnit: 'millisecond', timeZoneName: 'never' }`, which is one of the forms above; `toString` rounds an offset of seconds, such as a city's before standard time, to minutes, which moves the instant. A `PlainTime` has no such form.

An instant is shown in the time zone the expression's `timeZone` names, such as `timeZone=|America/New_York|` or `timeZone=$zone`, or else in the Localizer's. `createLocalizer` takes it as `timeZone`, and without one reads the browser's once, when it creates the Localizer; a time zone `Intl` does not accept fails the creation:

```ts
const localizer = await createLocalizer({ locale: 'ja', timeZone: 'Asia/Tokyo' })
```

A time zone of letters alone, such as `UTC`, needs no quotes (`timeZone=UTC`); one with `/`, such as `America/New_York`, is quoted with `|…|`. Name a time zone in a message only when the text is about that place, such as a shop's opening hours in its city: `Opens at {$open :time timeZone=|Europe/Paris|}`. Leave it out otherwise, so that the Localizer's time zone, the reader's unless the application names one, applies to every message alike.

A value without an offset, such as `2026-12-24` or a `Temporal.PlainDate`, is floating: it reads the same in every time zone, as a due date or a birthday should. Shown with the name of a time zone, under `timeZoneStyle`, it is first placed at that zone's wall-clock time: a time the zone skips moves forward by the skip, and one it repeats takes the earlier instant. `timeZone=input` shows an instant in its own time zone, the offset its string writes or a `ZonedDateTime`'s, and reports a floating value, which has none, as a `bad-operand` failure while showing it in the Localizer's.

The options that shape the text, such as `fields`, `length`, `precision`, and `timeZoneStyle`, take only a literal; [docs/functions.md](./docs/functions.md#dates-and-times) lists the values of each. `timeZone`, `hour12`, and `calendar` also take a variable, whose value is text: `hour12=$h` takes `'true'` or `'false'`. A literal time zone the build does not know stops the build; one a call gives that the browser does not know is a `bad-option` failure, and the expression is shown in the message's or the Localizer's time zone. A calendar it does not know is an `unsupported-operation` failure, and the date is shown in the locale's own. A translation keeps the function and the time zone its source gives each date, so it may add the weekday or change the length but not move the moment shown; `intlify import` refuses one that does.

Dates and times need the browser's `Intl.DateTimeFormat` to accept IANA time zone names and offsets such as `+09:00`, and to name a time zone by its offset (`timeZoneName: 'longOffset'`), which placing a floating value uses.

## From `Intl` to MF2

Code that formats with `Intl` and joins the result to text becomes one message, which a translation can reorder, with the value as a parameter. Each of these writes in a message what the `Intl` call beside it writes, in every locale:

| With `Intl` | In a message |
| --- | --- |
| `new Intl.NumberFormat(locale).format(n)` | `{$n :number}` |
| `new Intl.NumberFormat(locale, { maximumFractionDigits: 0 }).format(n)` | `{$n :number maximumFractionDigits=0}` |
| `new Intl.NumberFormat(locale, { useGrouping: false }).format(n)` | `{$n :number useGrouping=never}` |
| `new Intl.NumberFormat(locale, { style: 'percent' }).format(n)` | `{$n :percent}` |
| `new Intl.NumberFormat(locale, { style: 'currency', currency: 'EUR' }).format(n)` | `{$n :currency currency=EUR}`, or `{$n :currency}` given an `Amount` |
| `new Intl.PluralRules(locale).select(count)`, then a text for each form | `.input {$count :number}`, `.match $count`, and a variant for each form, `*` for the rest |
| `new Intl.DateTimeFormat(locale).format(d)`, or `d.toLocaleDateString(locale)` | `{$d :date length=short}` |
| `d.toLocaleString(locale)` | `{$d :datetime dateLength=short timePrecision=second}` |
| `d.toLocaleTimeString(locale)` | `{$d :time precision=second}` |
| `new Intl.DateTimeFormat(locale, { year: 'numeric', month: 'short', day: 'numeric' }).format(d)` | `{$d :date}` |
| `new Intl.DateTimeFormat(locale, { year: 'numeric', month: 'long', day: 'numeric' }).format(d)` | `{$d :date length=long}` |
| `new Intl.DateTimeFormat(locale, { weekday: 'long', year: 'numeric', month: 'long', day: 'numeric' }).format(d)` | `{$d :date fields=year-month-day-weekday length=long}` |
| `new Intl.DateTimeFormat(locale, { hour: 'numeric', minute: 'numeric' }).format(d)` | `{$d :time}` |
| `new Intl.DateTimeFormat(locale, { hour: 'numeric', minute: 'numeric', second: 'numeric' }).format(d)` | `{$d :time precision=second}` |
| `new Intl.DateTimeFormat(locale, { year: 'numeric', month: 'short', day: 'numeric', hour: 'numeric', minute: 'numeric' }).format(d)` | `{$d :datetime}` |
| `timeZone: 'UTC'` in the options | `timeZone=UTC` in the expression |

`dateStyle` and `timeStyle` have no counterpart: in Japanese, for one, `dateStyle: 'medium'` writes `2026/12/20` where `{$d :date}` writes `2026年12月20日`. So instead of

```ts
const price = new Intl.NumberFormat(locale, { style: 'currency', currency: 'EUR' }).format(total)
summary.textContent = `${count} items, ${price}`
```

write the whole text as one message, whose forms a translation chooses for itself:

```ts
summary.textContent = intent(
  mf2`.input {$count :number}
.match $count
one {{{$count} item, {$total :currency currency=EUR}}}
* {{{$count} items, {$total :currency currency=EUR}}}`,
  { count, total }
)
```

A value the code has formatted already is warned of where it is given to a message (`value-preformatted`): what `toLocaleDateString()`, `toFixed()`, and their kin return, or the `format()` of an `Intl.DateTimeFormat` or an `Intl.NumberFormat`. The message shows it in the form the code gave it, whatever locale it is shown in, and a translation cannot choose another. The analysis knows such a method by its name, unless the project writes a method of that name itself, or the call has more arguments than the platform's method takes, and follows what it returns through variables and functions in every file of the project, and through a list or the members of an object in the file that has it. It warns where the value can only be that, or text the code writes itself, such as `'free'`, and where one of those the value chooses among is, as in `label ?? total.toFixed(2)`, or its default is. It says nothing of a value that may be anything else, nor of what it does not follow, such as what a parameter is given or a loop reads of a list, what a class or an object in another object holds, a list the code adds to, a list or an object it hands to something else, what one it exports holds beside functions, and what a library returns. Check those yourself. A string the message reads as a date, with `:date`, `:time`, or `:datetime`, is not warned of: it has to be written as `2026-12-24` is, and the message gives it the form of its locale. A value that has to stay in one form, such as a date in a file name, is given with `noIntent(value, reason)`.

## Loading a locale

`createLocalizer` loads the generated module of the locale it binds, the first time a Localizer binds that locale, and a later Localizer for the same locale reuses it. An application therefore downloads only the locales it shows, and switching back to a locale loads nothing:

```ts
import { createLocalizer } from 'intlify/runtime'

const en = await createLocalizer({ locale: 'en' }) // loads en
const ja = await createLocalizer({ locale: 'ja' }) // loads ja
const back = await createLocalizer({ locale: 'en' }) // loads nothing
```

Switching to a locale for the first time waits for its module; formatting never loads anything. A load that fails is not kept, so creating the Localizer again loads again, and a locale the build did not request is refused before anything loads.

The modules of a production build, and the files it lowered, carry one identity, the `link` of its Release manifest. A Localizer refuses a locale module or a file from another build, whose messages may be numbered differently, and names it with both identities, so a deployment that mixes the files of two builds fails rather than shows the wrong text. The dev server's modules carry none.

The application chooses the locale. Nothing exports the requested locales at run time yet, so the application lists them, falls back to the default one, and sets the document's language too:

```ts
import { createLocalizer } from 'intlify/runtime'
import * as page from './page'

const requested = ['en', 'ja']
const asked = new URLSearchParams(location.search).get('locale')
const locale = asked !== null && requested.includes(asked) ? asked : 'en'
document.documentElement.lang = locale

const localizer = await createLocalizer({ locale })
localizer.instantiate(page).render()
```

## Files and Localizers

A Localizer formats the messages of a module it instantiates in its locale. An application instantiates only its entry module; each file the entry imports what needs a Localizer from is instantiated for the same Localizer when that is first read:

```ts
import { createLocalizer } from 'intlify/runtime'
import * as page from './page'

const localizer = await createLocalizer({ locale: 'ja' })
const { default: Page } = localizer.instantiate(page)
new Page().show(view)
```

A Localizer keeps one instance of each module, so instantiating the module again gives the same exports, and two Localizers never share one.

What formats a message needs a Localizer: an `mf2` declaration, and a function, class, or `const` that calls `intent()` or `intentNodes()`, writes a string to an element, or reads a name that needs a Localizer. It is created for each instance. What needs none, such as a constant or a helper that only computes, stays as written and runs once, when the module is evaluated, for every Localizer:

```ts
import { intent, mf2 } from 'intlify'

// Once, for every Localizer.
const SHOWN = 9999
function shown(count: number): number {
  return Math.min(count, SHOWN)
}

// For each Localizer.
const inboxCount = mf2`{$count :number} messages`
export function countLabel(count: number): string {
  return intent(inboxCount, { count: shown(count) })
}
export const labels = { save: intent('Save'), cancel: intent('Cancel') }
```

Creating what needs a Localizer may run nothing else of the application, so at the top of a file it is a function; a class that extends only a name imported or declared before it and has no static block, computed key, or decorator; or a `const` that binds one name to a function, an arrow function that does not read `arguments`, an `mf2` tag, a literal, a name imported or declared before it, an `intent()` without parameters, one of these that `noIntent()` keeps, or an object or array of them, which a static field of the class may hold too. `labels` above is therefore formatted once for each Localizer. Anything else there that needs a Localizer stops the build: a statement that formats or reads what needs one, which would run once for no Localizer, a `let` or `var`, and a `const` that holds another call, an `intent()` with parameters, or a name whose value may change later, by a statement after it or in a function. `intlify registry update` and `intlify status` warn of [such places](./docs/diagnostics.md#warnings) in every file, and say how to mend them. Move such code into a function that another module calls through a Localizer, as the entry module calls `localizer.instantiate(page).render()`. By then `DOMContentLoaded` may have passed, and so may `load`: wait for the first only while `document.readyState` is `'loading'`, for the second only while it is not `'complete'`, and otherwise do at once what the code waited for. What needs another script in the page's HTML waits for `load` instead, as that script may not have run yet; where it is a module, import it.

A custom element extends `HTMLElement`, which its file neither imports nor declares, and is defined by a statement, so declare it in such a function, and call that from the entry module, as in `localizer.instantiate(card).defineCard()`:

```ts
import { intent } from 'intlify'

export function defineCard(): void {
  class Card extends HTMLElement {
    connectedCallback(): void {
      this.textContent = intent('Nothing here yet')
    }
  }
  customElements.define('app-card', Card)
}
```

A page defines a name once, so its elements stay in the locale of the Localizer that defined them until the page loads again.

Files import each other by relative paths, such as `./inbox` or `../inbox.ts`; an alias or a path mapping, such as `@/inbox`, that names a source file stops the build, which follows only relative paths. A name that needs a Localizer, imported from another file by name, as its default, or through `export { … } from`, is that file's for the same Localizer. Everything else is imported as written, packages included.

Import such a name by its name. The build stops, and the commands warn, where one is read from the namespace of an `import * as`, as with `page.render` or `page[name]`, where the namespace is taken apart, as with `const { render } = page` or `{ ...page }`, and where it is asked for its names, as with `'render' in page` or `for (const name in page)`. It does not see one that `export * as` passes on, that `import()` gives, that `import.meta.glob()` takes out of each module, as with `{ import: 'render' }`, or that is read once the namespace itself was given to a function or kept in a variable, an object, or an array. There the page fails when it calls it, and with a glob that is `eager` the build does, as it finds no such export. So write an `export { … } from` for the first, let a glob give whole modules, and give each module that it or `import()` loads to the Localizer, which the function that loads it takes as a parameter:

```ts
import type { Localizer } from 'intlify/runtime'

export async function openSettings(view: Element, localizer: Localizer): Promise<void> {
  const settings = localizer.instantiate(await import('./settings'))
  settings.render(view)
}
```

A module Intlify does not read, such as one outside `src`, cannot import a name that needs a Localizer: the browser and the build find no such export.

## Messages shared between files

An `mf2` declaration may be exported and imported by a relative path, so several files use one message, which is translated once:

```ts
// messages.ts
import { mf2 } from 'intlify'

export const greeting = mf2`Hello {$name}!`

// header.ts
import { intent } from 'intlify'
import { greeting } from './messages'

export function render(name: string): void {
  title.textContent = intent(greeting, { name })
}
```

A use of an imported declaration is a use of that declaration: it gives the parameters the declaration takes, and the build stops at the use where they differ. The declaration may be imported by name, renamed, or as the default, which is declared with a `const` first and then given as `export default greeting`, and passed on with `export { … } from` or `export *`; a conditional may choose among declarations of the file and imported ones.

The same message declared twice is translated twice, and the commands say so (`message-repeated`). Declare it once, or, where the text means something else in each place, [say what each is for](#saying-what-a-message-is-for).

A declaration is read only as the message of `intent()` or `intentNodes()` and in an export of it. Any other read of its value stops the build where it is read, since a declaration gives no text of its own: handing it to a function, giving it as a parameter, writing it to an element, or renaming it with a `const`. A read in a type position, such as `typeof greeting`, reads no value.

## When a value fails

A value a message cannot take fails the expressions that read it: `undefined` or `null` for a name the call gives, or a value of another kind, such as a string where the message formats a number. What a call does then is chosen when the Localizer is created:

```ts
import { createLocalizer } from 'intlify/runtime'

const localizer = await createLocalizer({
  locale: 'ja',
  errors: 'report',
  onError(error) {
    telemetry.send({ type: error.type, parameter: error.parameter, use: error.use })
  }
})
```

- `errors: 'throw'` throws the first failure as a `MessageError`, and the call shows nothing.
- `errors: 'report'` shows the text with each failed expression as its fallback value, such as `{$count}`, isolated like any value, and chooses the catch-all variant where the message selects on that value. It then gives each failure to `onError`, or, without a handler, writes each distinct failure to the console once.

Without `errors`, the build decides: the dev server, and the tests run on it, throw, and a production build (`vite build`) reports, whatever its mode. Giving `onError` does not change that. A `MessageError` holds the MF2 error type (`unresolved-variable`, `bad-operand`, `bad-option`, `bad-selector` or `unsupported-operation`, when the browser's `Intl` cannot create what the message asks for), the parameter, the locale, and the number the build gave the call, never the value. A failure is reported once for each expression that reads the value, so a declaration that fails is reported once, and a value only an unchosen variant reads fails nothing. Parameters that do not fit the message, such as a name it does not take, one it needs left out, or something other than a plain object, throw either way.

## Text chosen by state

A conditional expression can choose the text an element shows, and every text it may show is translated:

```ts
import { intent, mf2, noIntent } from 'intlify'

const syncing = mf2`Syncing…`
const synced = mf2`All changes saved`

badge.textContent = pending ? 'Busy' : 'Ready'
status.textContent = intent(pending ? syncing : synced)
hint.textContent = pending ? intent('Please wait') : ''
note.textContent = pending ? noIntent(detail, 'Server-provided text') : 'Done'
```

Assigned to an element the build can follow from `document.querySelector()` or `document.createElement()`, each branch may be a string, `intent()`, `noIntent()`, a value that comes from one of these, or another such conditional. A branch holding any other value, such as `error.message`, stops the build there until it is excluded with `noIntent()`. `intent()` may choose among `mf2` messages declared in the module or imported from another file, which have to take the same parameters. The build never evaluates the condition: it stays in the application and chooses at run time. A string without a letter, such as an empty one, is not a message.

A value comes from `intent()` or `noIntent()` when the build can follow it there: a `const` that one initializes, a property of a `const` object literal each property of which comes from one, objects nested in it included, and a call, by its name, of a function each `return` of which gives such a value, declared with `function` or held by a `const`, and neither `async` nor a generator. The value may be declared in another file and imported. The build does not follow a parameter, a `let` or `var`, a method, a computed key, an array, or a function that calls itself, directly or through another. To choose by a key, have such a function return each, such as `case 'sent': return intent('Sent')` and `default: return noIntent('', 'No title')`, or put what a table holds into an element with `replaceChildren(labels[state])`, which takes any value. Code that writes a property of such an object through its `const`, in its file or in one that imports it, by assignment, `delete`, `++` and `--`, or `Object.assign(said, other)`, stops the build, since the values the build checked might no longer be the object's. So does code that puts such an object, or one in it, in another object, by assignment, as in `state.said = said` or `state = { ...state, said }`, or with `Object.assign()`, since a write through the other object would go unseen; a whole copy, `structuredClone(said)`, may be put there. A write through anything else, such as a `let` that holds the object, an array, or an object with other values, that is declared with it, a namespace it is imported in, or a function it is passed to, is not followed:

```ts
const said = { saving: intent(syncing), saved: intent(synced) }

function countLabel(count: number): string {
  return intent(inboxCount, { count })
}

status.textContent = pending ? said.saving : said.saved
inbox.textContent = countLabel(count)
```

## Attributes

Text written to the `aria-label`, `title`, `placeholder` or `alt` of such an element is translated too, whether it is assigned to the property or passed to `setAttribute` after the attribute's name:

```ts
field.setAttribute('placeholder', 'Search messages')
field.title = 'Search by sender or subject'
clear.setAttribute('aria-label', 'Clear the search')
logo.alt = 'Intlify logo'
```

Each text is listed for translation with its attribute, so the same wording as a placeholder and as a button's name is translated for each.

A value known only at run time, such as an `alt` text taken from a record, stops the update and the build where it is written, as it does at `textContent`, and so does a conditional with such a branch: write UI text as one message with `intent()`, and keep a value that must not be translated, such as a file name, with `noIntent(value, reason)`.

## Links inside a sentence

Markup marks where a sentence needs an element, such as a link or emphasis, so each translation can place it where its word order puts it. `intentNodes`, from `intlify/dom`, assembles such a message into DOM nodes, with a function for each markup name that creates its element:

```ts
import { mf2 } from 'intlify'
import { intentNodes } from 'intlify/dom'

const help = mf2`Read the {#link}documentation{/link} or {#strong}ask us{/strong}.`

box.replaceChildren(
  intentNodes(help, {
    link: () => {
      const anchor = document.createElement('a')
      anchor.href = '/docs'
      return anchor
    },
    strong: () => document.createElement('strong')
  })
)
```

It returns a `DocumentFragment`. The text and each value become Text nodes, which parse nothing, so neither a translation nor a value can add an element or an attribute: the application creates every element. An open markup, such as `{#link}`, or a standalone one, such as `{#icon/}`, calls its function once with the markup's options, such as `href` of `{#link href=$url}`, each text or a number a parameter gives; the text up to its close markup, `{/link}`, is appended after any children the function gave the element. A function has to return an element, and not one the call has already placed; anything else fails the call, whatever `errors` says, as does a mapping without a function for a markup name. The message takes the forms `intent()` takes, and the parameters come after the mapping.

The mapping is an object written at the call, or one a `const` holds, of the same file or of another that exports it, which several uses may share; a `const` that only renames another, or an import, holds the same object. It has to name every markup of the message, or of each message a conditional may choose, and the message's open and close markup have to nest as elements do; otherwise the build stops. Code in any file that writes one of the object's properties through such a `const` or an import of it, by assignment, `delete`, or `++` and `--`, stops the build as well, since the names the build checked might no longer be the object's; an object no use takes as its mapping may be written. The build does not follow a write through anything else, such as a `let` that holds the object; the call then fails only when a markup's function is missing. The `const` may stand at the top of the file: a mapping whose functions only create elements needs no Localizer and is created once, and one that needs a Localizer takes the forms a top-level `const` that needs one takes, as [Files and Localizers](#files-and-localizers) describes. Files that assemble the same markup can share one mapping that a file of its own exports, imported by a relative path; an object that cannot be read as a mapping is reported in the file that declares it:

```ts
// elements.ts
export const elements = {
  link: () => document.createElement('a'),
  strong: () => document.createElement('strong')
}

// help.ts
import { elements } from './elements'

export function render(): void {
  help.replaceChildren(intentNodes(helpMessage, elements))
  reply.replaceChildren(intentNodes(replyMessage, elements))
}
```

A translation keeps the markup of its source, which it may move: `intlify import` refuses one that drops, adds, or renames markup or changes its options, and, where a use assembles the message, one whose markup does not nest. A build generates the code that assembles only for the messages a use assembles. Shown as text, by `intent()` or at an attribute, a message has no markup, so a message with markup that no use assembles is warned of at its declaration.
