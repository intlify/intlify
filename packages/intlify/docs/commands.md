# Commands

What the commands that localize an application take and write: `intlify init`, `registry`, `sync`, `import`, `status`, and `release`. [The README](../README.md) shows the steps they take a project through. `intlify fmt`, which formats MF2 files, is a command of its own, with options of its own: it takes `--reporter json` where these take `--json`, and by default reads its configuration from an `intlify.config.json` of another form, so in the directory of a project it needs `--config` with a file of its own. `intlify lint` and `intlify check` do nothing yet.

## Options and help

Each of them takes `--config <FILE>` (the configuration file, `intlify.config.json` by default), `--profile <PROFILE>` (the profile, when the file declares several), `--cwd <DIR>` (to run as if started in that directory), and `--json`, before or after the command; `intlify init` takes no `--profile`, since the file it writes has one profile, and `intlify release verify` takes neither `--config` nor `--profile`, since it reads a build's output, not the project. An option's value is written after it or after `=`, and after `=` when it starts with `-`. A list, such as `--target-locale`, takes its values separated by commas (`--target-locale ja,fr`) or given again; a switch, such as `--agents`, is turned off with `--no-agents` or `--agents=false`; and `--` ends the options. `intlify <command> --help` shows what a command takes, with examples, and with `--json` the same as one JSON document. A mistyped option, or a mistyped command below `intlify registry` or `intlify release`, names the one it is close to, and the help to read.

## What a command writes

Without `--json`, a command writes what it did, its warnings and errors, and what to run next on standard error. On standard output it writes only what a script reads: the file or directory it wrote (`intlify.config.json`, `.intlify/registry`, `.intlify/work-set.json`, or `.intlify/store`) when standard output is not a terminal, the table of `intlify status`, with a tab between its cells when standard output is not a terminal, and the identity of the Release `intlify release verify` checked, when it is not one either. `intlify init` names the configuration file there even when the sources stop it, since the file stays. Where both go to one place, such as a log, the file or directory comes last, after what the command did, and the table first, before what is said of it. An error starts with `Error:`, says what failed and why, and ends with the commands that recover, when there are any, each after what it does; a warning starts with `Warning:`. Each warning and each diagnostic of the sources is shown. Any other list shows five items, says how many more there are, and names the command that shows them all; `intlify status`, which it names for the changes of an update, shows no ID the update retired, so run the update with `--json` where you need each of those. The other places that a warning is about are shown three at most, with how many more there are: with `--json`, a message that is repeated has each, and the `kept` of `intlify status` has each place that keeps a text.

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

Below its table, `intlify status` counts the text a project keeps as written on purpose, and `intlify status --kept` lists each in place of the messages: its place, the start of its text, what keeps it, and the reason given for it. With `--json`, each text is whole.

| Kept by | What it keeps |
| --- | --- |
| `noIntent()` | The value it is called with |
| `annotation` | The strings of the statement after an annotation with `noIntent`, shown as many as fit and how many more there are; `--json` has each |
| `translate="no"` | The text, or an attribute a reader is told, of an element of `index.html` marked with it, or in one; it gives no reason |

Nothing checks these: a string marked only to make a warning go away is shown as written in every locale. Read the list before a release, and after a coding agent has settled the warnings of a project.

## A message that is gone

An update retires the ID of a message whose declaration is gone.

So that no ID is retired by mistake, an update looks for the text of such a message in its file, and writes nothing when it finds it there as a string that nothing decides about and that was not there before, as when the import of `intent` or the property the text is written to is misspelt. Mend it, and the message keeps its ID; to go on without the message, keep its text as written, with `noIntent()` or an annotation, or remove it. A dev server that updates the registry (`devUpdates`) also writes nothing when it finds the message commented out, which `intlify registry update` takes for gone. Where the same edit writes another message with that text right below, that one goes on with the ID instead, as a line that was written anew: once the first one is mended or back, it is asked about as a new message.

## Machine-readable output

Each command takes `--json`, before or after its name.

When the command succeeds, it writes one JSON document on standard output, indented when standard output is a terminal and on one line otherwise, and nothing on standard error. The document is keyed by what the command is about: `config`, `registry`, `agents`, and `claude` for `intlify init`, with the call that adds the plugin in `plugin`; `registry` for `intlify registry init`, `update`, and `confirm`, and in it for `intlify init`, `update`, and `confirm` each change (`changes`) and how many of each (`counts`, `null` when there is none); `workSet` for `intlify sync`, with how many of its `items` are `required`, `optional`, and `revisions` of a translation there is, and in `untranslated` each place `--revise` names whose message has none; `store` for `intlify import`, with how many translations it `imported` and how many optional items were `left` empty; `messages` with a `summary` for `intlify status`, in the order of their places, each message with its `source` in MF2, as the work set writes it, and `kept`, each [text kept as written](#the-text-kept-as-written) with what keeps it in `by` (`noIntent`, `annotation`, or `translate`), each text it keeps, whole, in `places`, and its `reason`, or `null`; and `release` for `intlify release verify`, with the output's `directory`, the Release's `identity` and `link`, and each of its `files`. A command that changes something says how in `outcome` (`created`, `updated`, `written`, `imported`, `removed` when `intlify sync` finds nothing left to translate and removes the work set that was there, or `unchanged`, as when `intlify import` finds no candidate filled and none that has to be). For `intlify init`, `agents` and `claude` say the same of `AGENTS.md` and `CLAUDE.md` (`created`, `added`, `updated`, `unchanged`, or `left`), and are `null` when the file was left out. A `CLAUDE.md` is `left` when it is a symbolic link to another file than the `AGENTS.md` beside it, or when it holds nothing but a path, as Git writes a link where links are off. When the link leads to another file than the `AGENTS.md` beside it, add the line `@AGENTS.md` to that file yourself, with the path from its directory, unless it has the line already; when the file is no link, write the line in place of the path. Every document has `warnings`, each with its `reason` (a diagnostic's code, or a reason below), `about` (the one parameter, bound of the analysis, or member of the configuration it names; every other place of a message that is repeated; some of the places that keep a text as written, and how many more there are, each of which the `kept` of `intlify status` has; or `null`), `message`, `fix` (`null` when the build gives none), and `place`, and `next`, the commands to run next, each as a line for a shell (`command`), as its words (`argv`), and with `when` to run it. The help and the version, asked for with `--json`, are documents of their own, without `outcome`, `warnings`, or `next`.

When the command fails, it writes nothing on standard output and one JSON document, on one line, on standard error: `status` (`action_required` or `error`), `reason`, `message` (the headline the text starts its error with), `next` (the commands that recover), `data` (what the command found, such as the profiles to choose from, the declarations and IDs of an update that stopped at a choice, with the messages that are commented out (`commentedOut`), each of which keeps its ID when it is uncommented first, the text kept as written of a check that failed, or what `intlify init` wrote), `issues` (each problem that stopped it, with its `field`, `reason`, and `message`; a diagnostic's `reason` is [its code](./diagnostics.md#diagnostics), and it also has its `about`, `fix`, and `place`, an item of the work set its `intentId`, `revision`, `locale`, and `place`, and a translation `intlify status --check` finds the same, with a `fix` when the locale is one `Intl` does not accept, which no other translation mends), and `retryable`, which is `false`. With `blocking_diagnostics` and `check_failed` it has `warnings` too, each as above, when there are any.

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
| `unknown_place` | 2 | `intlify sync --revise` names a place where no message is declared; `intlify status` shows the place of each |
| `release_missing` | 2 | `intlify release verify` finds no Release manifest in the directory; build for production first, or name the build's output directory |
| `invalid_config` | 1 | The configuration file is not one; `issues` names each member that is not right, and is empty when the file is not JSON, is too large, or is not a file |
| `blocking_diagnostics` | 1 | The sources cannot be read as they are; `issues` names each place |
| `candidates_rejected` | 1 | A candidate the work set needs is missing, one is not valid, or an entry answers nothing or another translation than there is; `issues` names each item |
| `config_exists`, `registry_exists` | 1 | `intlify init` or `intlify registry init` finds what it would write |
| `release_mismatch` | 1 | A file the Release manifest names is missing or differs, or the manifest's identity is not the digest of its content; `issues` names each |
| `release_invalid` | 1 | The Release manifest is not JSON, is too large, is not a regular file inside the directory, or is not one this version reads |
| `check_failed` | 1 | `intlify status --check` finds a translation that is missing, stale, or invalid, or a warning that [stops a build](./diagnostics.md#warnings) too, which every one does but `fallback_unused`, `text-kept-elsewhere`, and `message-repeated`; `issues` names each translation, and `warnings` each warning |
| Any other | 1 | The registry, the Store, the work set, or the file system refused the command; a file of `.intlify/` that a merge, an editor, or a formatter broke has to be put back as it was before, as `next` says |

An issue or a warning not from the analysis names `invalid_value` (a member of the configuration), `candidate_missing`, `entry_unsolicited`, `entry_translated`, `translation_changed`, or `candidate_invalid` (an item of the work set), `number_function_on_text` (a translation formats as a number a parameter its source leaves as text), `candidate_unchanged` (a translation is the same as its source, in another language), `build_warning` or `build_error` (what the build says in a sentence), `fallback_unused` (what the configuration says of a fallback to no effect), `translation_missing`, `translation_stale`, or `translation_invalid` (a translation `intlify status --check` finds), or `identity_changed`, `file_outside`, `file_missing`, `file_unreadable`, or `file_changed` (what `intlify release verify` finds).
