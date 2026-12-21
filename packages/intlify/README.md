# intlify

Write the UI text of an application in its source, and let Intlify localize it.

This package stays private while Intlify is experimental. Its root entry exports only the authoring intrinsics `intent`, `mf2`, and `noIntent`, and its `intlify/dom` entry only `intentNodes`. A build integration replaces every call to them and removes the import, so none of them runs in an application; calling one that was not replaced throws.

Coding agents: read [AGENTS.md](./AGENTS.md) in this package before changing UI text, the configuration, or anything under `.intlify/`.

## Getting started

The commands below are experimental: they exist only in a build of the command line with its `experimental` feature, and what they write is marked as test-owned. Intlify builds an application only with Vite for now, Vite+ included, through its plugin `intlify/vite`.

1. Create the configuration file and an empty identity registry:

   ```sh
   intlify init --target-locale ja
   ```

   `intlify init` writes `intlify.config.json` with one profile, `app`, creates the registry in `.intlify/registry`, and adds a short section to `AGENTS.md` that points coding agents at this package's guide. It asks nothing, writes nothing over an existing configuration file or registry, and leaves the project as it was when it stops. `--source-locale` names the locale UI text is written in (`en` by default), `--target-locale` each locale to translate it into, and `--project` the project's ID (by default made from the `package.json` name, else the directory's name). `--no-agents` leaves `AGENTS.md` alone.

2. Add the plugin to the Vite configuration:

   ```ts
   import intlify from 'intlify/vite'
   import { defineConfig } from 'vite'

   export default defineConfig({
     plugins: [intlify({ devUpdates: true })]
   })
   ```

   A Vite+ project imports `defineConfig` from `vite-plus` instead. `config` names the configuration file, relative to the Vite root (`intlify.config.json` by default), and `profile` the profile when the file declares several. With `devUpdates`, the dev server updates the registry as source files change; without it, a new message makes its module fail on the dev server until `intlify registry update` runs. A build never updates the registry.

3. Write UI text in the source, in the source locale. A string literal written to `textContent`, `innerText`, `ariaLabel`, `title`, `placeholder`, or `alt`, or set with `setAttribute()` as the `aria-label`, `title`, `placeholder`, or `alt` attribute, of an element from `document.querySelector()`, `document.getElementById()`, or `document.createElement()`, written to directly or through a `const` in the function that found or made it, is localized as it is; write anything else with `intent()`, and text that stays as written with `noIntent()`. Text shown in a way Intlify does not follow, such as through an element reached through an object, an array, or a parameter, is left as written; [What Intlify follows](#what-intlify-follows) lists which of those ways are warned of. Create a Localizer and instantiate the entry module, as [Files and Localizers](#files-and-localizers) shows.

4. After editing UI text, run `intlify registry update`. It gives each new message an ID. Where the sources cannot be read, it stops and names each place; where an edit may have moved a message, it stops and prints the `intlify registry confirm` commands to choose with.

5. To translate, run `intlify sync`. It writes `.intlify/work-set.json`, one item for each message and locale without a translation; run again, it keeps each candidate already filled for a message whose text has not changed, and says how many it kept and dropped. Fill each item's `candidate` with the translation in MF2, using the parameters of its `source`, and run `intlify import`. It checks every item and writes them all into `.intlify/store`, or writes nothing and names each problem. `intlify status` shows each message, its ID, and whether each requested locale has a current translation of it; with `--check`, it also exits `1` when a translation is missing, stale, or invalid, or a warning remains, such as of text in `index.html` (a warning of the configuration does not count), so a script or a coding agent can stop on it.

6. Build. A production build stops while a translation it needs is missing, stale (the message changed since it was translated), or not valid, and names each by its message and locale, with the commands that make it. It is made from one state of the project: when the configuration, the identity registry, the Store, or a source changes while it runs, it stops and names what changed, such as `the Store changed during the build`. Beside its output, it writes `intlify-release.json`, the Release manifest, which records what the build read, the definition each message selected in each locale, and the digest of each file that holds a generated module or a lowered unit; two builds of the same project write the same manifest. `intlify release verify <dir>` checks a copy of the output, such as a deployment, against it (`dir` is `dist` unless named): it names each file that is missing, differs, or is not a regular file inside the directory, as a link that leads out of it, and a manifest changed after the build, and exits `1`.

### Options and help

Every command above takes `--config <FILE>` (the configuration file, `intlify.config.json` by default), `--profile <PROFILE>` (the profile, when the file declares several), `--cwd <DIR>` (to run as if started in that directory), and `--json`, before or after the command; `intlify init` takes no `--profile`, since the file it writes has one profile, and `intlify release verify` takes neither `--config` nor `--profile`, since it reads a build's output, not the project. An option's value is written after it or after `=`, and after `=` when it starts with `-`. A list, such as `--target-locale`, takes its values separated by commas (`--target-locale ja,fr`) or given again; a switch, such as `--agents`, is turned off with `--no-agents` or `--agents=false`; and `--` ends the options. `intlify <command> --help` shows what a command takes, with examples, and with `--json` the same as one JSON document. A mistyped option, or a mistyped command below `intlify registry` or `intlify release`, names the one it is close to, and the help to read.

### What a command writes

Without `--json`, a command writes what it did, its warnings and errors, and what to run next on standard error. On standard output it writes only what a script reads: the file or directory it wrote (`intlify.config.json`, `.intlify/registry`, `.intlify/work-set.json`, or `.intlify/store`) when standard output is not a terminal, and the table of `intlify status`, with a tab between its cells when standard output is not a terminal. An error starts with `Error:`, says what failed and why, and ends with the commands that recover, each after what it does; a warning starts with `Warning:`. A list shows five items, says how many more there are, and names the command that shows them all.

### Machine-readable output

Every command above, `intlify status` among them, takes `--json`, before or after the command.

When the command succeeds, it writes one JSON document on standard output, indented when standard output is a terminal and on one line otherwise, and nothing on standard error. The document is keyed by what the command is about: `config`, `registry`, and `agents` for `intlify init`; `registry` for `intlify registry init`, `update`, and `confirm`, with each change and how many of each; `workSet` for `intlify sync`; `store` for `intlify import`; `messages` with a `summary` for `intlify status`; and `release` for `intlify release verify`, with the output's `directory`, the Release's `identity` and `link`, and each of its `files`. A command that changes something says how in `outcome` (`created`, `updated`, `written`, `imported`, `removed` when `intlify sync` finds nothing left to translate and removes the work set that was there, or `unchanged`). Every document has `warnings`, each with its `reason` (a diagnostic's code, or a reason below), `message`, `fix` (`null` when the build gives none), and `place`, and `next`, the commands to run next, each as a line for a shell (`command`), as its words (`argv`), and with `when` to run it. The help and the version, asked for with `--json`, are documents of their own, without `outcome`, `warnings`, or `next`.

When the command fails, it writes nothing on standard output and one JSON document, on one line, on standard error: `status` (`action_required` or `error`), `reason`, `message` (the headline the text starts its error with), `next` (the commands that recover), `data` (what the command found, such as the profiles to choose from, or the declarations and IDs of an update that stopped at a choice), `issues` (each problem that stopped it, with its `field`, `reason`, and `message`; a diagnostic also has its `fix` and `place`, an item of the work set its `intentId`, `revision`, `locale`, and `place`, and a translation `intlify status --check` finds the same, with a `fix` when the locale is one `Intl` does not accept, which no other translation mends), and `retryable`, which is `false`.

In both documents, a path is relative to the directory of the configuration file, except the `config.path` of `intlify init`, which is the configuration file as the command line named it, and the paths of `intlify release verify`, which are relative to the directory it checks, named in `directory` as the command line named it.

The exit code says the same as `status`, with `--json` and without it: `0` when the command did what it was asked, `2` with `action_required`, when the command line names what the command does not take or something it needs is not there, and `1` with `error`, when it found what stops it.

| `reason` | Exit code | When |
| --- | --- | --- |
| `unknown_option`, `unknown_command`, `invalid_arguments` | 2 | The command line names an option or command the command does not take, or holds what it cannot read |
| `config_missing` | 2 | No configuration file is there; run `intlify init` |
| `profile_required`, `unknown_profile` | 2 | The file declares several profiles, or not the one named; `next` reads each |
| `missing_project`, `invalid_project`, `invalid_locale` | 2 | `intlify init` cannot name the project, or a value it was given is not one |
| `registry_missing` | 2 | No identity registry is kept; run `intlify registry init` |
| `identity_update_required` | 2 | A message has no ID yet; run `intlify registry update` |
| `identity_choice_required` | 2 | An edit may have moved a message; `next` holds each confirmation to choose from |
| `work_set_missing` | 2 | `intlify import` finds no work set; run `intlify sync` |
| `release_missing` | 2 | `intlify release verify` finds no Release manifest in the directory; build for production first, or name the build's output directory |
| `invalid_config` | 1 | The configuration file is not one; `issues` names each member that is not right, and is empty when the file is not JSON, is too large, or is not a file |
| `blocking_diagnostics` | 1 | The sources cannot be read as they are; `issues` names each place |
| `candidates_rejected` | 1 | A candidate of the work set is missing or not valid; `issues` names each item |
| `config_exists`, `registry_exists` | 1 | `intlify init` or `intlify registry init` finds what it would write |
| `release_mismatch` | 1 | A file the Release manifest names is missing or differs, or the manifest's identity is not the digest of its content; `issues` names each |
| `release_invalid` | 1 | The Release manifest is not JSON, is too large, is not a regular file inside the directory, or is not one this version reads |
| `check_failed` | 1 | `intlify status --check` finds a translation that is missing, stale, or invalid, or a warning other than `config_unread`; `issues` names each translation, and `warnings` each warning |
| Any other | 1 | The registry, the Store, the work set, or the file system refused the command |

An issue or a warning not from the analysis names `invalid_value` (a member of the configuration), `candidate_missing`, `entry_unsolicited`, or `candidate_invalid` (an item of the work set), `number_function_on_text` (a translation formats as a number a parameter its source leaves as text), `build_warning` or `build_error` (what the build says in a sentence), `config_unread` (a member of the configuration this version does not read yet), `translation_missing`, `translation_stale`, or `translation_invalid` (a translation `intlify status --check` finds), or `identity_changed`, `file_outside`, `file_missing`, `file_unreadable`, or `file_changed` (what `intlify release verify` finds).

### What Intlify follows

| Written | What happens |
| --- | --- |
| A string literal written to `textContent` or `innerText` of an element from `document.querySelector()`, `document.getElementById()`, or `document.createElement()`, directly or through a `const`, in the function that found or made it | Localized as it is |
| A string literal written to `ariaLabel`, `title`, `placeholder`, or `alt` of such an element, or set with `setAttribute()` as `aria-label`, `title`, `placeholder`, or `alt` | Localized as it is |
| `intent()`, an `mf2` declaration, and `intentNodes()` | Localized wherever they are |
| A value computed at run time written to `textContent` or `innerText` of such an element | Stops the update and the build (`sink-value-dynamic`) |
| A string, or a value computed at run time, written without `intent()` or `noIntent()` to `textContent` or `innerText` of any other element or object, or a literal written to an attribute of something else found through the document | Left as written, with a warning (`receiver-unproven`) |
| A literal shown through `innerHTML`, `outerHTML`, `insertAdjacentHTML()`, `insertAdjacentText()`, `document.createTextNode()`, `document.title`, an `aria-` attribute other than `aria-label`, `alert()`, `confirm()`, or `prompt()`, or through `append()`, `prepend()`, `before()`, `after()`, `replaceWith()`, or `replaceChildren()` on something found through the document, or set as an attribute on it with an optional call (`?.`) of `setAttribute()` | Left as written, with a warning (`text-unfollowed`) |
| A literal written to `ariaLabel`, `title`, `placeholder`, or `alt`, or set with `setAttribute()` as one of those attributes, of something not found through the document, such as an element reached through an object, an array, or a parameter | Left as written, without a warning: objects that are no elements have these names too |
| Text in an HTML file, a `data-` attribute, or a field's `value` | Not read; each run of text in `index.html` is warned of (`page-text`) unless its element, or one it is in, is marked `translate="no"` |

A warning stops nothing. `noIntent(value, reason)` keeps text as written without one, and an empty string, which clears text, is never warned of.

### The configuration file

```json
{
  "schemaVersion": "0",
  "profiles": {
    "app": {
      "projectId": "mail",
      "selectionScope": "mail.web",
      "requestedLocales": ["en", "ja"],
      "defaultRequestedLocale": "en",
      "defaultSourceLocale": "en"
    }
  }
}
```

| Member | What it holds |
| --- | --- |
| `schemaVersion` | The string `"0"`. |
| `profiles` | One profile under each ID. A command reads the only one, or the one `--profile` names. |
| `projectId` | The project's ID, an identity: lowercase letters, digits, `.`, `_`, and `-`, starting and ending with a letter or a digit. The registry belongs to it. |
| `selectionScope` | The part of the project the registry covers, an identity such as `mail.web`. |
| `requestedLocales` | The locales the application is built for, the source locale among them. |
| `defaultRequestedLocale` | One of `requestedLocales`. Nothing else reads it yet. |
| `defaultSourceLocale` | The locale UI text is written in. |

A profile needs all five. It may also declare `policies`, `targetProfiles`, `deploymentGroups`, `coverage`, `delivery`, `localeNegotiation`, and `messageFallback`, which nothing reads yet; any other member is refused. A build and `intlify status` warn of `messageFallback` and `coverage` (`config_unread`), which would change what a build selects: a build uses only the direct translation of each message into each requested locale. Every problem of the file is reported at once. A locale is checked for its form only, so `jp` is taken as written.

The registry keeps `projectId` and `selectionScope` from when it is made, and `defaultSourceLocale` from the first `intlify registry update`: changing one after that stops the commands until the old value is back. Otherwise remove `.intlify/registry` beside the configuration file and run `intlify registry init` and then `intlify registry update`, each with the `--config` and `--profile` you give the other commands; they give every message a new ID, so no translation in `.intlify/store` applies any more. A locale may be added to `requestedLocales` at any time: `intlify sync` then lists every message to translate into it.

### What a project keeps

| Path | What it is | Commit it |
| --- | --- | --- |
| `intlify.config.json` | The configuration | Yes |
| `.intlify/registry/` | The identity registry: each message's ID, and copies of the sources it was updated from | Yes |
| `.intlify/store/` | The imported translations, one file for each locale | Yes |
| `.intlify/work-set.json` | The work set `intlify sync` writes; a successful `intlify import` removes it | No |

Intlify reads the source files under `src`, not HTML files: text in `index.html`, such as its `<title>`, is not localized. `intlify registry update`, `intlify status`, and a build warn of each run of it (`page-text`), unless its element, or one it is in, is marked `translate="no"`. A page that is there and not read, such as one larger than 1 MiB, one that is not UTF-8 text, or a link that leads out of the project, is warned of as such (`page-unread`), since its text is not checked. Write UI text from code, such as `document.title = intent('Inbox')`, and mark text that stays the same in every locale, such as a language's own name, with `translate="no"`.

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

Since a number given for an unannotated placeholder is not grouped, a year or an identifier keeps its digits together in every locale, such as `2026` rather than `2,026`; only the locale's digits and decimal separator apply. Annotate a count that should be grouped with `:number` or `:integer`:

```ts
const copyright = mf2`© {$year}`
footer.textContent = intent(copyright, { year: 2026 })

const downloads = mf2`{$count :number} downloads`
total.textContent = intent(downloads, { count: 12345 })
```

`:integer` rounds a value to the nearest integer before it formats it or selects by it, taking a value halfway between two integers away from zero, as `:number` rounds by default: `2.5` reads as `3` and selects the variant for 3, and `-2.5` reads as `-3`.

A literal works as an operand too: `{42 :number}` formats the number 42, and `{|a b|}` the text `a b`. A number literal a numeric function cannot read, such as `{|horse| :number}`, stops the build. Attributes, such as `{$name @translate=no}`, never change the text.

An option may take its value from a variable, a parameter as in `{$amount :number minimumFractionDigits=$digits}` or a declaration such as `.input {$digits :integer}`, except `select`, which takes only a literal. A declaration an option reads is evaluated only when the expression's own value has not failed. The variable's value has to be one the option takes: a whole number in range, or one written as digits, for a digit option, and one of the option's keywords otherwise. Any other value, `undefined` included, is reported as a `bad-option` failure, as [When a value fails](#when-a-value-fails) describes, and the option is left out while the rest of the expression formats. Formats for such options are created when a call needs them and kept in a cache of at most 256, shared by every module.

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

A translation may choose by other keys, or not choose at all, but `:string` stays: a parameter the source formats as text takes no numeric function, and one it formats as a number takes no `:string`. A parameter the source leaves unannotated may take either; `intlify import` takes a translation that formats it as a number, and warns, since a call may give it text. The build checks the Store's translations again, as a Store can be edited by hand: it stops at one `intlify import` would refuse, and gives the same warning, as [Warnings](#warnings) describes.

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

const price: Amount = { value: 1234.5, currency: 'USD' }
total.textContent = intent('Price: {$price :currency}', { price })
```

A translation keeps the function its source gives each of these parameters, and the options that fix what a value means: the amount `:offset` adds or subtracts, and the currency of `:currency`. `intlify import` refuses a translation that changes them.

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

The options that shape the text, such as `fields`, `length`, `precision`, and `timeZoneStyle`, take only a literal. `timeZone`, `hour12`, and `calendar` also take a variable, whose value is text: `hour12=$h` takes `'true'` or `'false'`. A literal time zone the build does not know stops the build; one a call gives that the browser does not know is a `bad-option` failure, and the expression is shown in the message's or the Localizer's time zone. A translation keeps the function and the time zone its source gives each date, so it may add the weekday or change the length but not move the moment shown; `intlify import` refuses one that does.

Dates and times need the browser's `Intl.DateTimeFormat` to accept IANA time zone names and offsets such as `+09:00`, and to name a time zone by its offset (`timeZoneName: 'longOffset'`), which placing a floating value uses.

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

Creating what needs a Localizer may run nothing else of the application, so at the top of a file it is a function; a class that extends only a name imported or declared before it and has no static block, computed key, or decorator; or a `const` that binds one name to a function, an arrow function that does not read `arguments`, an `mf2` tag, a literal, a name imported or declared before it, an `intent()` without parameters, or an object or array of these, which a static field of the class may hold too. `labels` above is therefore formatted once for each Localizer. Anything else there that needs a Localizer stops the build at its place: a statement that formats or reads what needs one, which would run once for no Localizer, a `let` or `var`, and a `const` that holds a call or an `intent()` with parameters. Move such code into a function, and receive the function from `localizer.instantiate(module)`.

Files import each other by relative paths, such as `./inbox` or `../inbox.ts`; an alias or a path mapping, such as `@/inbox`, that names a source file stops the build, which follows only relative paths. A name that needs a Localizer, imported from another file by name, as its default, or through `export ... from`, is that file's for the same Localizer. Such a name is imported by name rather than read from a namespace, and a namespace of such a file is read by a member's name, not a computed one. Everything else is imported as written, packages included.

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

A use of an imported declaration is a use of that declaration: it gives the parameters the declaration takes, and the build stops at the use where they differ. The declaration may be imported by name, renamed, or as the default, and passed on with `export { … } from` or `export *`; a conditional may choose among declarations of the file and imported ones.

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

Assigned to an element the build can follow from `document.querySelector()` or `document.createElement()`, each branch may be a string, `intent()`, `noIntent()`, a value that comes from one of these, or another such conditional. A branch holding any other value, such as `error.message`, stops the build there until it is excluded with `noIntent()`. `intent()` may choose among `mf2` messages declared in the module or imported from another file, which have to take the same parameters. The build never evaluates the condition: it stays in the application and chooses at run time. An empty string clears the text and is not a message.

A value comes from `intent()` or `noIntent()` when the build can follow it there: a `const` that one initializes, a property of a `const` object literal each property of which comes from one, objects nested in it included, and a call, by its name, of a function each `return` of which gives such a value, declared with `function` or held by a `const`, and neither `async` nor a generator. The value may be declared in another file and imported. The build does not follow a parameter, a `let` or `var`, a method, a computed key, an array, or a function that calls itself, directly or through another. Code that writes a property of such an object through its `const`, in its file or in one that imports it, by assignment, `delete`, or `++` and `--`, stops the build, since the values the build checked might no longer be the object's; a write through anything else, such as a `let` that holds the object, is not followed:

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

A value known only at run time, such as an `alt` text taken from a record, is shown as written: unlike at `textContent`, it does not stop the build. The build warns of it instead, at its place, so it is not left untranslated without a word; a conditional with such a branch is left as written whole. Excluding the value with `noIntent()` says it is not to be translated and removes the warning.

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

## Warnings

What stops nothing is reported as a warning, each at its place: by `intlify registry update` and `intlify registry confirm` on standard error, by the dev server in its log, and by a build through Vite's warnings.

## Diagnostics

`intlify registry update` and a build stop at a diagnostic that blocks the analysis, and report one that stops nothing as a warning. Each names its place and the text there, then its code, what the code means, and how to fix it:

```text
src/page.ts:35:26  'Hello, ' + view.name + '!'
    sink-value-dynamic: A value computed at run time is written to `textContent`, so it cannot be translated as one message.
    fix: Write the whole text as one message with placeholders, such as `intent('Hello, {$name}!', { name })`, returned from the function that builds it and with `.match` for counts. Keep a value as written with `noIntent(value, reason)` only when it must not be translated, such as a brand name or a name the user typed.
```

A diagnostic about one parameter names it after the code, as in `parameter-missing ($name)`, and one about a bound of the analysis names the bound. A message that is not valid MF2 is reported by the parser's code, such as `unclosed-expression`, with the parser's description of what is wrong.

| Code | What it means | How to fix it |
| --- | --- | --- |
| `alias-chain` | An element is reached through more `const` renames than the analysis follows. | Use the element through fewer renames. |
| `annotation-bytes` | An `@intlify` annotation is longer than the analysis reads. | Shorten the annotation. |
| `ast-nodes` | A source file has more syntax than the analysis reads. | Split the code into smaller functions or files. |
| `attribute-value-dynamic` | A value computed at run time is written to an attribute Intlify follows, and is left as written. | If it is UI text, write it as one message with `intent()`; otherwise keep it as written with `noIntent(value, reason)`. |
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
| `exclusion-reason-empty` | `noIntent()` gives an empty reason. | Say why the text stays as written, such as `'Brand name'`. |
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
| `metadata-comment-form` | A comment names `@intlify` but is not a block comment that starts with it, so it is not read. | Write the annotation as a block comment that starts with `@intlify`, such as `/* @intlify {"description": "Save button"} */`. |
| `metadata-json-malformed` | What follows `@intlify` is not one JSON value. | Write one JSON object after `@intlify`. |
| `metadata-member-duplicate` | The annotation names a member twice. | Name each member once. |
| `metadata-member-unknown` | The annotation has a member other than `sourceLocale`, `surfaceClass` and `description`. | Remove the member, or correct its spelling. |
| `metadata-misplaced` | An annotation is not directly before a statement. | Put the annotation directly before the statement that declares the message. |
| `metadata-not-object` | The annotation's JSON value is not an object. | Write a JSON object, such as `{"description": "Save button"}`. |
| `metadata-repeated` | More than one annotation comes before the same statement, so none of them applies. | Merge them into one annotation. |
| `metadata-target-absent` | The statement after the annotation declares no message of its own. | Put the annotation directly before the statement that declares the message. |
| `metadata-target-ambiguous` | The statement after the annotation declares more than one message, so which one it describes is not known. | Put each message in its own statement, each with its own annotation. |
| `metadata-target-reference` | The statement after the annotation only uses a shared declaration, whose metadata a use cannot change. | Put the annotation before the `mf2` declaration instead. |
| `metadata-value-empty` | An annotation member's value is empty. | Give the member some text, or remove it. |
| `metadata-value-invalid` | An annotation's value is empty or longer than allowed. | Give the value some text, or shorten it. |
| `metadata-value-not-string` | An annotation member's value is not a string. | Write the value as a string. |
| `module-reference` | `intent()` names an import that is not an `mf2` declaration of a source file Intlify follows. | Import the declaration by a relative path from the file under `src` that exports it. |
| `occurrence-owner-foreign` | A place belongs to another project than the one analyzed. | This is not caused by the source; report it to Intlify with the code that shows it. |
| `occurrence-role-invalid` | A place was given a role other than a declaration's. | This is not caused by the source; report it to Intlify with the code that shows it. |
| `origin-argument-unsupported` | Text is written to an element found by something other than one string literal. | Find the element with one string literal, such as `document.querySelector('#title')`, or write the text with `intent()`. |
| `origin-scope-dynamic` | Text is written to an element found in a function that `with` or a direct `eval` makes dynamically scoped. | Remove the `with` statement or the direct `eval`, or write the text with `intent()`. |
| `page-text` | Text in `index.html` is not read, so it is shown as written in every locale. | Write UI text in a source file with `intent()`, such as `document.title = intent('Inbox')`; mark text that stays as written, such as a language's own name, with `translate="no"`. |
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
| `receiver-unproven` | Text is written to an element Intlify does not follow, so it is left as written and not localized. | Write UI text with `intent()`, keep other text with `noIntent(value, reason)`, or find the element with `document.querySelector()` or `document.getElementById()` in the function that writes to it. |
| `references` | A source file uses more messages than the analysis reads. | Split the code into smaller functions or files. |
| `sink-compound-assignment` | `textContent` or `innerText` is updated with an operator such as `+=`, which builds text from pieces. | Assign the whole text as one message, such as `element.textContent = intent('{$count} new', { count })`. |
| `sink-descriptor` | An `mf2` declaration is written to `textContent`, but a declaration is not text. | Write `intent(declaration)` instead. |
| `sink-value-dynamic` | A value computed at run time is written to `textContent` or `innerText`, so it cannot be translated as one message. | Write the whole text as one message with placeholders, such as `intent('Hello, {$name}!', { name })`, returned from the function that builds it and with `.match` for counts. Keep a value as written with `noIntent(value, reason)` only when it must not be translated, such as a brand name or a name the user typed. |
| `source-locale-absent` | No source locale applies to this message. | Set `defaultSourceLocale` in the configuration file. |
| `source-locale-rejected` | The source locale an annotation names for this message is not accepted. | Remove the `sourceLocale` annotation, so that the message is in the configuration's `defaultSourceLocale`. |
| `surface-class-absent` | No surface class applies to this message. | Remove the `surfaceClass` annotation, so that the default applies. |
| `surface-class-unknown` | The surface class an annotation names is not one Intlify knows. | Remove the `surfaceClass` annotation, so that the default applies. |
| `surrogate-escape` | A string spells half of a surrogate pair, which message text cannot hold. | Write the whole character, or one `\u{...}` escape for it. |
| `table-written` | Code changes a property of a `const` object whose values are text written with `intent()` or `noIntent()`. | Leave the object as it is declared; make another object for other text. |
| `template-escape-invalid` | A tagged template has an escape with no value. | Correct the escape, or write the character itself. |
| `template-substitution` | The message is a template literal with substitutions, so its text is not known before run time. | Write each value as a placeholder and pass it as a parameter, such as `intent('Hello, {$name}!', { name })`. |
| `text-unfollowed` | A string is shown in a way Intlify does not follow, such as `innerHTML`, `append()` or `document.title`, so it is not localized. | Write UI text with `intent()`, or with `intentNodes()` from `intlify/dom` when it holds markup; keep other text with `noIntent(text, reason)`. |
| `total-bytes` | The source files together are larger than the analysis reads at once. | Split the code into smaller functions or files. |
| `tracked-origins` | One function finds more elements than the analysis follows. | Split the code into smaller functions or files. |
| `unit-bytes` | A source file is larger than the analysis reads. | Split the code into smaller functions or files. |
| `unit-not-text` | The file is not UTF-8 text. | Save the file as UTF-8. |
| `units` | The project has more source files than the analysis reads at once. | Split the code into smaller functions or files. |
| `unrepresentable-scalar` | The text holds a character that MF2 message text cannot carry. | Remove the character, or pass it as the value of a parameter. |
| `usage-profile-unregistered` | A usage was given without a usage profile. | This is not caused by the source; report it to Intlify with the code that shows it. |
