# Commands

What the commands that localize an application take and write: `intlify init`, `registry`, `sync`, `import`, `status`, `defer`, and `release`. [The README](../README.md) shows the steps they take a project through. `intlify fmt`, which formats MF2 files, is a command of its own, with options of its own: it takes `--reporter json` where these take `--json`, and by default reads its configuration from an `intlify.config.json` of another form, so in the directory of a project it needs `--config` with a file of its own. `intlify lint` and `intlify check` do nothing yet.

## Options and help

Each of them takes `--config <FILE>` (the configuration file, `intlify.config.json` by default), `--profile <PROFILE>` (the profile, when the file declares several), `--cwd <DIR>` (to run as if started in that directory), and `--json`, before or after the command; `intlify init` takes no `--profile`, since the file it writes has one profile, and `intlify release verify` takes neither `--config` nor `--profile`, since it reads a build's output, not the project. An option's value is written after it or after `=`, and after `=` when it starts with `-`. A list, such as `--target-locale`, takes its values separated by commas (`--target-locale "ja,fr"`) or given again; a switch, such as `--agents`, is turned off with `--no-agents` or `--agents=false`; and `--` ends the options. `intlify <command> --help` shows what a command takes, with examples, and with `--json` the same as one JSON document. A mistyped option, or a mistyped command below `intlify registry` or `intlify release`, names the one it is close to, and the help to read.

## What a command writes

Without `--json`, a command writes what it did, its warnings and errors, and what to run next on standard error. On standard output it writes only what a script reads: the file or directory it wrote (`intlify.config.json`, `.intlify/registry`, `.intlify/work-set.json`, `.intlify/store`, or `.intlify/deferred/places.jsonl`) when standard output is not a terminal, the table of `intlify status`, whole or [the rows there is room for](#how-much-it-writes), with a tab between its cells when standard output is not a terminal, and the identity of the Release `intlify release verify` checked, when it is not one either. Only standard error says that the table is a part, so a script that needs all of it reads [`--json`](#machine-readable-output). `intlify registry update` and `intlify registry confirm` name the record of the [places that are put off](#places-that-are-put-off) too, on a second line, where they take something out of it. `intlify init` names the configuration file there even when the sources stop it, since the file stays. Where both go to one place, such as a log, the file or directory comes last, after what the command did, and the table first, before what is said of it. An error starts with `Error:`, says what failed and why, and ends with the commands that recover, when there are any, each after what it does; a warning starts with `Warning:`.

### How much it writes

A command writes at most 16,000 bytes for a reader, on both streams together, and at most 9,500 bytes where it fails, with an exit code other than 0. No one reads the thousands of places that a large application has to settle, and the tool through which a coding agent runs a command cuts a longer text, often in the middle and without a word, and that of a command that fails sooner. Where there is room for each place, each is listed. Otherwise the report is a part: it says how much there is, and names the command that lists more. One of `intlify registry update` then reads like this, with more in place of each `…`:

```text
Error: Couldn't read the sources. 394 diagnostics stop the command.
  sink-value-dynamic: A value computed at run time is written to `textContent` or `innerText`, so …
  fix: Write the whole text as one message with placeholders, such as …
  394 places in 8 files; the first 5:
    src/billing.ts:5:21  `Moved ${time}`
    …

Warning: The project has 888 warnings that stop a production build
  text-undecided: Nothing says whether a reader sees this string, so it would be shown as …
  fix: If a reader sees it, write it with `intent()` from `intlify`, where the whole …
  888 places in 36 files; the first 5:
    src/archive.ts:4:3  'Read more'
    …

Files to settle first, by their diagnostics, then their warnings:
  src/inbox.ts  113 diagnostics, 62 warnings
  src/compose.ts  97 diagnostics, 140 warnings
  …
  and 16 more files: 256 warnings

To list what is left in the first file to settle, run:
    intlify status --path src/inbox.ts
After fixing each issue, run:
    intlify registry update
```

What a part has depends on what there is much of:

- **Diagnostics and warnings.** Each that stops the command, and the first five places of each kind of warning; where that is too much still, the first five or fewer of each kind of both. Where not even one of each has room beside how to fix it, the report leaves out how: the command it names says it of what is in its files, and [the table of the codes](./diagnostics.md#diagnostics) of every kind.
- **The messages of `intlify status`.** Each, where all of them have room beside the rest; and else, of a whole project, those that lack a current translation alone, when any does.
- **What `--deferred` lists.** The first places of each kind, as of a warning.
- **What `--kept` and `--unasked` list.** Likewise each, or else, of a whole project, each text that is kept with the start of its reason, and each string that is not asked about once, at its first place, with how many it is at.
- **What a command did.** The IDs that an update retired, and the translations that an import warns of, as far as there is room. No command lists either later, but `.intlify/registry/artifacts/update.json` holds each such ID until the next update, which with `devUpdates` the next save may bring, as a decision whose `kind` is `retire`, and the document of `intlify import --json` each such translation. Any other list, such as of the IDs that `intlify registry confirm` kept, stops after its first few, or sooner where those have no room, and says how many more there are.

So settle a large application part by part: run the `intlify status` that a report names, settle what it lists, and run `intlify registry update`, which gives each new message its ID and names the next part. A report names the first few files that one report has all the places of, or, of a first file with more, one kind of its places. `intlify status` stops while a message has no ID yet, so update before you run it again.

Two things are written whole however long they are, so a report with one of them may take more room: a command to run, since only the whole of it runs, such as one that chooses which ID each of hundreds of moved messages keeps; and the first item of a list where it is longer than a report by itself, such as the row of a text kept for a reason of many pages. The other places that a warning is about are shown three at most, with how many more there are, and of a value of more than 400 bytes that the command was given, an error says the start and the end. With `--json`, a command writes [one document](#machine-readable-output) that holds all there is, however much: a message that is repeated has each place, and the `kept` of `intlify status` has each place that keeps a text.

## A part of the project

`intlify status --path <PATH>` lists what one file or directory holds, and nothing else: its messages, its warnings and errors, and what is counted below them. Give it again for each of several. A path is read from the directory of the configuration file, as every report writes it, or else from the one the command runs in. `intlify status --kind <KIND>` lists only the diagnostics with one [code](./diagnostics.md), such as `text-undecided`, in place of the messages. With both, it lists those of that kind in those files. `--check` is about the whole project and takes neither, and `--kind` goes with neither `--kept` nor `--unasked`. With `--deferred`, both choose among [the places that are put off](#places-that-are-put-off).

Either way the command reads the whole project, since a file may use what another one exports. So it stops where it would stop without them, and says how many of the project's diagnostics are in the part it was asked for; where none is, it names the files that have them. Once nothing is left in a part, it names the files to settle next. A path Intlify does not read, and a code no diagnostic has, are errors, since an empty list would say that nothing is left there. Of `page-text` it knows what `index.html` holds, and each page of which something is put off: a build reads every page it serves.

Where a list of one kind, of the messages, or of `--kept` or `--unasked` is still longer than [a command writes at once](#how-much-it-writes), the command that goes on with it stands right below it: the same one with `--next <PLACE>`, which lists it from that place on, the first there was no room for, and says how many come before it. Of the files that `--path` names, such a list has everything, part after part: each message, each place of a string, and the whole of each reason. `--next` is for reading on before the list is worked on: an edit that takes lines out above that place moves what comes after them, and the next part passes over as much. The next `intlify registry update` names a warning that was passed over again, but no string of `--unasked` and no text of `--kept`: after such an edit, list its file again from the start. With `--json` there is no `--next`, as the document holds each.

## The states of a translation

`intlify status` gives each message a state in each requested locale, as a build sees it:

| State | What the locale has | What a build does |
| --- | --- | --- |
| `source` | The message as it is written | Shows it |
| `translated` | A current translation | Shows it |
| `fallback` | No translation a build can use, and leave to [fall back](./configuration.md#falling-back-to-another-locale) | Shows the definition in another locale |
| `missing` | No translation | Stops |
| `stale` | Only a translation made before the message changed | Stops |
| `invalid` | A translation a build refuses, as when it was edited by hand | Stops |

The table shows a `fallback` with the locale shown, as in `fallback fr`, and, where there is a translation, with what keeps a build from using it, as in `fallback fr (stale)`. A line for each locale says how many of its messages fall back and where to. With `--json`, a message's `locales` holds each state, and its `fallbacks` holds, for each locale it falls back in, the `definitionLocale` it is shown in, and the `reason` and `message` of what is wrong with the translation. `intlify status --check` does not fail on a `fallback`, which the configuration allows; require a translation there to have it fail.

## The text kept as written

Below its table, `intlify status` counts the text a project keeps as written on purpose, and `intlify status --kept` lists each in place of the messages: its place, the start of its text, what keeps it, and the reason given for it, or the start of that in [a long list](#how-much-it-writes) of a whole project. With `--json`, each text is whole.

| Kept by | What it keeps |
| --- | --- |
| `noIntent()` | The value it is called with |
| `annotation` | The strings of the statement after an annotation with `noIntent`, shown as many as fit and how many more there are; `--json` has each |
| `translate="no"` | The text, or an attribute a reader is told, of an element marked with it, or in one, in `index.html` or in markup the code writes; it gives no reason |

Nothing checks these: a string marked only to make a warning go away is shown as written in every locale. Read the list before a release, and after a coding agent has settled the warnings of a project.

## The strings no warning asks about

Below its table, `intlify status` also counts the strings that nothing decides about and that it does not ask about either, since each [reads as a name](../README.md#strings-that-read-as-names), such as `'done'` or `'user-id'`. `intlify status --unasked` lists each in place of the messages, with its place and the start of its text; [a long list](#how-much-it-writes) of a whole project has those that read alike once, and `--path` each of them. Look there for a text without a space, such as `'none'`, `'loading...'`, or `'3D'`, which a reader would see as written in every locale. With `textCheck` [turned off](./configuration.md#asking-about-every-string), nothing is asked about, and nothing counted.

## Places that are put off

`intlify defer` records places as not settled yet. From then on they stop no command, no dev server, and no build, and no warning names them. What reads the sources says how many there are instead, unless something else than a diagnostic stops it, such as a message that has no ID yet. [The README](../README.md#putting-off-what-is-not-settled) says when to use it. It changes no source, and settles nothing.

| Option          | What it puts off                                                           |
| --------------- | -------------------------------------------------------------------------- |
| `--all`         | Every place that the commands name                                         |
| `--path <PATH>` | What one file or directory holds; give it again for each of several        |
| `--kind <KIND>` | What has one code, in the files that `--path` names or else in all of them |

It takes `--all` alone, or one of the others or both. The commands do not know the pages a build serves besides `index.html`, so these are left out, with `--all` and with a directory that holds them: name each once by its own path, as in `intlify defer --path about.html`. From then on they read it, as long as something in it is put off. A page outside the directory of the configuration file cannot be put off. These are the codes that can be:

| What they are about | Codes |
| --- | --- |
| Text that is shown without being settled | `sink-value-dynamic`, `attribute-value-dynamic`, `sink-compound-assignment`, `text-unfollowed`, `markup-text`, `markup-value`, `receiver-unproven`, `receiver-binding-unsupported`, `receiver-captured`, `receiver-evidence-invalidated`, `origin-argument-unsupported`, `origin-scope-dynamic` |
| What a warning asks about | `text-undecided`, `markup-text-undecided`, `page-text` |

Most other codes tell of a mistake, of a file that cannot be read, or of code that has to move before it runs with a Localizer. They are to be fixed, and `intlify defer` says how many of them the whole project has left. `text-undecided-rest` is about all the strings after the first 65,536 of a file at once: `intlify defer` puts each of them off by itself, as `text-undecided`, or as `markup-text-undecided` where it is markup. `fallback_unused`, `text-kept-elsewhere`, and `message-repeated` stop nothing, so there is nothing to put off.

The record is `.intlify/deferred/places.jsonl`, one line for each place, or for each that reads the same, with how many there are. It knows a place by its file, its code, and its text: the string, the template, or the whole value that is shown, or one text in markup; for a code about the element (`receiver-…` and `origin-…`), and for `sink-compound-assignment`, the whole assignment or call, with what the code calls the element in it. A change of that text makes it another place, which stops, and so does a move of it to another file. Two things are no change:

- **How the text is laid out.** Blanks, parentheses, commas, semicolons, comments, and which quotation marks a string has do not count, so a formatter leaves most places as they are. They do not count inside a string either: a comma added to a sentence stops nothing. A formatter that writes the key of an object without its quotation marks, a number in another way, or the markup of an `html` template anew does change a text that holds one.
- **What is settled in the text**, or is a place of its own, such as a text in markup. But a string that nobody decided about counts, in the values of an `intent()` too, so a new one there stops. So does settling one in a value that was put off as a whole, such as `'Close'` in `button.title = label ?? 'Close'`, since that takes it out of the text: settle the whole statement at once.

Where a file holds a text more often than the record says, nothing tells which one is new, so each is named, with how many were deferred: settle as many as were not.

`intlify status --deferred` lists the places in place of the messages, those of each code together, with what the code means and how to fix it, also while something else stops the other commands. Once one is settled in the source, or removed with it, it is gone from the sources: `intlify status` names it, and `intlify status --check` fails until `intlify registry update` or `intlify registry confirm` takes it out of the record: a text written later would be taken for it. A dev server with `devUpdates` takes none out, so that a place that is there again after an undo is still deferred. The places of a file that cannot be read now, as while it has a syntax error, or that only another [profile](./configuration.md) reads, stay in the record, and `--deferred` says how many there are. So do those of the strings that `textCheck` asks about while it is [turned off](./configuration.md#asking-about-every-string).

No command takes a place out of the record while the sources hold it. Where too much was put off, put the record back as it was, from version control, or delete it, and put off what is to stay so.

Commit the record. The `.gitattributes` beside it has Git keep the lines of both sides of a merge, and the next update takes out what either has settled. Read what a merge, a pick, or a revert changed in it: a text that stops on one side passes there too once a line for it comes from the other. Where each side put off a new place of one text in the same file, the merged record has one for the two, so a command names each place of that text. Settle first what neither side put off, of what `intlify status --path <FILE>` lists, since `intlify defer --path <FILE>` then puts off all that the file has left. Where a merge that does not read the attributes, such as one a hosting service makes, leaves marks in the record, take out the lines of the marks alone (`deferred_unreadable`).

With `--json`, the document of a command that reads the sources has `deferred`, with the `count` of the places that are put off, and the number of `files` they are in. That of `intlify status` has more in it: each that is `gone` from the sources, with its code as the `reason`, its `path` and its `text`, and the `count` of them, and, in `unread`, the `path` of each file that was not read, with the `count` of its places. With `--deferred`, it has the places too, in `kinds`, each an item as in `warnings`, but without `stopsBuild`. That of `intlify registry update`, of `intlify registry confirm`, and of `intlify init`, which updates the registry too, has what was `removed` from the record, as in `gone`. Where a diagnostic stops a command, or `intlify status --check` fails, `deferred` is in its `data`, as in the document of `intlify status`. That of `intlify defer` has the `path` of the record there too, and says in `added` how many places it put off, in how many `files`, and how many of each code in `kinds`, in `deferrable` how many more could be, and in `remaining` how many are left of each code that cannot be.

## A message that is gone

An update retires the ID of a message whose declaration is gone, and names it, or the first of [very many](#how-much-it-writes), with its text and where it was; so does a dev server that updates the registry (`devUpdates`), in its log. Its translations stay in the Store. When the message comes back, the next update gives it a new ID, which has none of them, or asks for one, as when the message was only commented out. To give it the old one, run `intlify registry confirm --restore <PLACE> --from <ID>` instead, with the place where the message is now, as `path:line:column`. A dev server with `devUpdates` updates at each save, so stop it first. A message that has a new ID already is taken out once more, and the registry updated, before it is put back.

So that no ID is retired by mistake, an update looks for the text of such a message in its file, and writes nothing when it finds it in a string that nothing decides about, as when the import of `intent` or the property the text is written to is misspelt. An annotation decides about it only where its reason is new to the file: one whose reason an annotation gave before may be there for other strings, and decides only about those that were there. Mend what broke the message, so that it is declared as it was, and it keeps its ID; to put its text off decides nothing about the message, and the update stops as before. Declared in another way, as with `intent()` where it was the property that made it a message, it may get a new one: give it the old ID as above. To go on without the message, keep its text as written wherever the update names it, with `noIntent()` or an annotation whose reason is new to the file, or remove it; where the string has an annotation above it already, give that one another reason. A place whose strings are for no reader, such as an `Error` or a log, decides about them too: a message that becomes a string of one is gone.

A string that was there before does not count where the code tells it from the message, though nothing decides about it, as in a project whose warnings are not settled yet: where it is in the same function, listener, or `case` as before, is given to the same function, property, or name, or has the same lines around it or the same code next to it, and none of this says that it is the message instead. It counts where nothing tells the two apart, as when `toast('Saved')` and `toast(intent('Saved'))` become one `toast('Saved')`, and where something says the one and something else the other, as when the edit brings the string to the function that the message was in. So the update may name a string that the message never was: decide about that one as well, and update again. It cannot tell a message that the edit writes just as such a string was, and in place of it, from one that is gone: the file is the same.

A dev server with `devUpdates` also writes nothing when it finds the message commented out, which `intlify registry update` takes for gone. Where the same edit writes another message with that text, the ID may go on with that one: the first one, once it is mended or back, is then a new message.

## Messages that change places

An update tells a message by the lines around it. Where lines that are the same but for their text change places, as those of functions of one shape do, it may ask nothing and leave each ID with its place. The messages are then `stale`, and `intlify sync` lists each with the translation of the other as its `previous`. Where their text is the same too, as that of an `Open` that names a state and of one that opens a file, nothing says so, and each shows the translation of the other. With a [`description`](../README.md#saying-what-a-message-is-for) for each, they are listed as well.

## Machine-readable output

Each command takes `--json`, before or after its name.

When the command succeeds, it writes one JSON document on standard output, indented when standard output is a terminal and on one line otherwise, and nothing on standard error. The document is keyed by what the command is about: `config`, `registry`, `agents`, and `claude` for `intlify init`, with the call that adds the plugin in `plugin`; `registry` for `intlify registry init`, `update`, and `confirm`, and in it for `intlify init`, `update`, and `confirm` each change (`changes`), a retired ID with the `text` of its message and where that was (`removedFrom`), and how many of each (`counts`, `null` when there is none); `workSet` for `intlify sync`, with how many of its `items` are `required`, `optional`, and `revisions` of a translation there is, and in `untranslated` each place `--revise` names whose message has none; `store` for `intlify import`, with how many translations it `imported` and how many optional items were `left` empty; `deferred` for `intlify defer`, and in the document of each of the others that reads the sources, for [the places that are put off](#places-that-are-put-off); `messages` with a `summary` for `intlify status`, in the order of their places, each message with its `source` in MF2, as the work set writes it, and `kept`, each [text kept as written](#the-text-kept-as-written) with what keeps it in `by` (`noIntent`, `annotation`, or `translate`), each text it keeps, whole, in `places`, and its `reason`, or `null`, and in `unasked` the `count` of the [strings no warning asks about](#the-strings-no-warning-asks-about), and with `--unasked` each in `places`, or `null` where the configuration has no string asked about, and, for [a part of the project](#a-part-of-the-project), in `filter` each `path` and the `kind` it is of, and in `totals` how many `messages`, `warnings`, and places put off (`deferred`) the project has, where `kind` chooses among the warnings alone; and `release` for `intlify release verify`, with the output's `directory`, the Release's `identity` and `link`, and each of its `files`. A command that changes something says how in `outcome` (`created`, `updated`, also where an update only took places out of the record of what is put off, `written`, `imported`, `deferred`, `removed` when `intlify sync` finds nothing left to translate and removes the work set that was there, or `unchanged`, as when `intlify import` finds no candidate filled and none that has to be). For `intlify init`, `agents` and `claude` say the same of `AGENTS.md` and `CLAUDE.md` (`created`, `added`, `updated`, `unchanged`, or `left`), and are `null` when the file was left out. A `CLAUDE.md` is `left` when it is a symbolic link to another file than the `AGENTS.md` beside it, or when it holds nothing but a path, as Git writes a link where links are off. When the link leads to another file than the `AGENTS.md` beside it, add the line `@AGENTS.md` to that file yourself, with the path from its directory, unless it has the line already; when the file is no link, write the line in place of the path. Every document has `warnings`, an item for each kind of them, with its `reason` (a diagnostic's code, or a reason below; one that says several things, as `fallback_unused` does, has an item for each), its `message`, its `fix` (`null` when the build gives none), whether it [stops a production build](./diagnostics.md#warnings) (`stopsBuild`), the `count` of its places, and the `places`, each with its `path`, `line`, `column`, and `text`, the start of what is written there, and what the warning is `about` there (the one parameter, bound of the analysis, or member of the configuration it names; every other place of a message that is repeated; some of the places that keep a text as written, and how many more there are, each of which the `kept` of `intlify status` has; or `null`), and, for a warning of `intlify import`, with the `intentId`, `revision`, and `locale` of the translation too; and `next`, the commands to run next, each as a line for a shell (`command`), as its words (`argv`), and with `when` to run it. The help and the version, asked for with `--json`, are documents of their own, without `outcome`, `warnings`, or `next`.

When the command fails, it writes nothing on standard output and one JSON document, on one line, on standard error: `status` (`action_required` or `error`), `reason`, `message` (the headline the text starts its error with), `next` (the commands that recover), `data` (what the command found, such as the profiles to choose from, the declarations and IDs of an update that stopped at a choice, with the messages that are commented out (`commentedOut`), each of which keeps its ID when it is uncommented first, the text kept as written and the strings no warning asks about of a check that failed, the `filter` and the `totals` of a part of the project, with how many `issues` and `warnings` the project has, or what `intlify init` wrote), `issues` (with `blocking_diagnostics`, an item for each kind of diagnostic that stopped it, as `warnings` has one for each kind of warning, with [its code](./diagnostics.md#diagnostics) as its `reason`; with `identity_update_required`, an item of that form for each reason why messages have no ID, but without an `about`; otherwise each problem, with its `field`, `reason`, and `message`, an item of the work set also with its `intentId`, `revision`, `locale`, and `place`, and a translation `intlify status --check` finds the same, with a `fix` when the locale is one `Intl` does not accept, which no other translation mends), and `retryable`, which is `true` only for `registry_changed`. With `blocking_diagnostics` and `check_failed` it has `warnings` too, each as above, when there are any.

`intlify init` writes its files first, and then, unless `--no-register` is given, reads the sources as `intlify registry update` does. When it cannot write one of its files, it tries to undo what it wrote before that; `data` has `agents`, with what it did to `AGENTS.md`, only when the section that it wrote there may be left. When it stops after that, as at text it cannot localize, its files stay, and `data` has `config`, `registry`, `agents`, `claude`, and `plugin`, as the document of one that succeeds does.

In both documents, a path is relative to the directory of the configuration file, except the `config.path` of `intlify init`, which is the configuration file as the command line named it, and the paths of `intlify release verify`, which are relative to the directory it checks, named in `directory` as the command line named it.

The exit code says the same as `status`, with `--json` and without it: `0` when the command did what it was asked, `2` with `action_required`, when the command line names what the command does not take or something it needs is not there, and `1` with `error`, when it found what stops it.

| `reason` | Exit code | When |
| --- | --- | --- |
| `unknown_option`, `unknown_command`, `invalid_arguments` | 2 | The command line names an option or command the command does not take, or holds what it cannot read |
| `config_missing` | 2 | No configuration file is there; run the command in the directory that holds it, or `intlify init` in a project without one |
| `profile_required`, `unknown_profile` | 2 | The file declares several profiles, or not the one named; `next` reads each |
| `missing_project`, `invalid_project`, `invalid_locale` | 2 | `intlify init` cannot name the project, or a value it was given is not one |
| `registry_missing` | 2 | No identity registry is kept; put `.intlify/` back if the project had one, since a new registry gives every message a new ID, or else run `intlify registry init` |
| `identity_update_required` | 2 | A message has no ID yet; run `intlify registry update` |
| `identity_choice_required` | 2 | An edit does not show whether a message is a new one, as one that moves or splits a text does not; `next` holds each confirmation to choose from |
| `declaration_missing` | 2 | A message is declared no more, but its text is still in its file, as [when its import is misspelt](#a-message-that-is-gone); `data.messages` names each, with where that text is (`place`) and where else it may be (`others`) |
| `work_set_missing` | 2 | `intlify import` finds no work set; run `intlify sync` |
| `unknown_place` | 2 | `intlify sync --revise` names a place where no message is declared; `intlify status --path <FILE>` shows the place of each in a file |
| `release_missing` | 2 | `intlify release verify` finds no Release manifest in the directory; build for production first, or name the build's output directory |
| `invalid_config` | 1 | The configuration file is not one; `issues` names each member that is not right, and is empty when the file is not JSON, is too large, or is not a file |
| `sources_not_captured` | 1 | A file under `src` cannot be [a source file](./configuration.md#which-files-are-source-files), or they are too many or too large; `data.paths` names each whose name or size is why, the largest, or the directories that hold the most |
| `blocking_diagnostics` | 1 | The sources cannot be read as they are; `issues` has each kind of diagnostic, with each place it is at |
| `candidates_rejected` | 1 | A candidate the work set needs is missing, one is not valid, or an entry answers nothing or another translation than there is; `issues` names each item |
| `config_exists`, `registry_exists` | 1 | `intlify init` or `intlify registry init` finds what it would write |
| `registry_changed` | 1 | Another command updated the identity registry meanwhile, so this one wrote nothing; run it again |
| `registry_outdated` | 1 | The identity registry has the form an earlier version of Intlify wrote, which is read no more; `next` makes it anew |
| `release_mismatch` | 1 | A file the Release manifest names is missing or differs, or the manifest's identity is not the digest of its content; `issues` names each |
| `release_invalid` | 1 | The Release manifest is not JSON, is too large, is not a regular file inside the directory, or is not one this version reads |
| `check_failed` | 1 | `intlify status --check` finds a translation that is missing, stale, or invalid, a warning that [stops a build](./diagnostics.md#warnings) too, which every one does but `fallback_unused`, `text-kept-elsewhere`, and `message-repeated`, or a place [put off](#places-that-are-put-off) that is gone from the sources; `issues` names each translation, and `warnings` each warning, and `data.deferred.gone` each place that is gone |
| `deferred_unreadable` | 1 | The record of [the places that are put off](#places-that-are-put-off) is not as Intlify writes it, as when a merge left its marks in it, or cannot be read; the message names the line, or says why, and, where that is not plain, what to do about it |
| Any other | 1 | The registry, the Store, the work set, or the file system refused the command; a file of `.intlify/` that a merge, an editor, or a formatter broke has to be put back as it was before, as `next` says |

An issue or a warning not from the analysis names `invalid_value` (a member of the configuration), `candidate_missing`, `entry_unsolicited`, `entry_translated`, `translation_changed`, or `candidate_invalid` (an item of the work set), `number_function_on_text` (a translation formats as a number a parameter its source leaves as text), `candidate_unchanged` (a translation is the same as its source, in another language), `identity_not_established` (the registry does not say which ID a message has), `build_warning` or `build_error` (what the build says in a sentence), `fallback_unused` (what the configuration says of a fallback to no effect), `translation_missing`, `translation_stale`, or `translation_invalid` (a translation `intlify status --check` finds), or `identity_changed`, `file_outside`, `file_missing`, `file_unreadable`, or `file_changed` (what `intlify release verify` finds).
