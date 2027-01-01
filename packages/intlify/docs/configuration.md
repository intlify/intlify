# The configuration file

`intlify init` writes `intlify.config.json`; [the README](../README.md) shows where it fits.

```json
{
  "schemaVersion": "0",
  "profiles": {
    "app": {
      "projectId": "mail",
      "selectionScope": "mail.web",
      "requestedLocales": ["en", "ja"],
      "defaultRequestedLocale": "en",
      "defaultSourceLocale": "en",
      "sources": {
        "exclude": ["**/*.test.*", "**/*.spec.*", "**/__tests__/**", "**/__mocks__/**"]
      }
    }
  }
}
```

| Member | What it holds |
| --- | --- |
| `schemaVersion` | The string `"0"`. |
| `profiles` | One profile under each ID. A command reads the only one, or the one `--profile` names. They share the registry, the Store, and the record of the [places that are put off](./commands.md#places-that-are-put-off) beside the file, so they describe one project: `projectId`, `selectionScope`, and `defaultSourceLocale` are the same in each. Update the registry with one that reads every file, since an update retires each message of the files its profile leaves out. |
| `projectId` | The project's ID, an identity: lowercase letters, digits, `.`, `_`, and `-`, starting and ending with a letter or a digit. The registry belongs to it. |
| `selectionScope` | The part of the project the registry covers, an identity such as `mail.web`. |
| `requestedLocales` | The locales the application is built for, each named once. The source locale is one of them, unless the application is never shown as it is written. |
| `defaultRequestedLocale` | One of `requestedLocales`. Nothing else reads it yet. |
| `defaultSourceLocale` | The locale UI text is written in. |
| `messageFallback` | The locales to try, in order, in the place of a requested locale. Left out, there are none. |
| `coverage` | Which requested locales may fall back to those. Left out, none may. |
| `sources` | `exclude`: the files under `src` that are no source files, such as tests. Left out, every `.ts`, `.mts`, `.js`, and `.mjs` file under `src` [is one](#which-files-are-source-files). `textCheck`: whether each string nothing decides about is asked about, `"warn"`, as when it is left out, or not, `"off"`. |

A profile needs the five from `projectId` to `defaultSourceLocale`; `messageFallback` and `coverage` are about [falling back to another locale](#falling-back-to-another-locale), and `sources` about [the files that are no source files](#files-that-are-no-source-files) and [asking about every string](#asking-about-every-string). It may also declare `policies`, `targetProfiles`, `deploymentGroups`, `delivery`, and `localeNegotiation`, which nothing reads yet; any other member is refused. The problems of the file are reported together, the first few of many, and each with `--json`. A locale is checked for its form only, so `jp` is taken as written.

The registry keeps `projectId` and `selectionScope` from when it is made, and `defaultSourceLocale` from its first update, which `intlify init` makes unless the sources stop it or it is run with `--no-register`: changing one after that stops the commands until the old value is back. Otherwise remove `.intlify/registry` beside the configuration file and run `intlify registry init` and then `intlify registry update`, each with the `--config` and `--profile` you give the other commands; they give every message a new ID, so no translation in `.intlify/store` applies any more. A locale may be added to `requestedLocales` at any time: `intlify sync` then lists every message to translate into it.

## Which files are source files

Each `.ts`, `.mts`, `.js`, and `.mjs` file under `src` is a source file, but for a declaration file, such as `types.d.ts`, one in a hidden directory or in `node_modules`, and one a pattern of `exclude` matches. Every command, the dev server, and a build stop, and say why, where they cannot take them all, whether the file they stop at has UI text or not:

- No path holds a control character, a `\`, or bytes that are not UTF-8. Every other is taken as it is, such as `src/components/UserMenu.ts`, `src/routes/[id].ts`, `src/+page.ts`, and `src/保存.ts`.
- No two paths differ only in how a letter with a mark is spelled, such as `é`, which is one character or two. Some systems, such as macOS, take the two for one file.
- No file or directory under `src` is a symbolic link.
- There are at most 4,096 source files, each of at most 4 MiB, and together of at most 64 MiB. Data that no reader sees, such as a table of icons, may go to a JSON file, which Intlify does not read.

A project may have 16,384 messages, a text that several places share with `mf2` being one, but fewer when most of them have several forms or uses each, since what the registry keeps of them all is bounded as well. It keeps at most 65,536 IDs, those of messages that are gone included. A command that stops at a bound says how far past it the project is, and what to do.

## Files that are no source files

`intlify init` writes four patterns, which leave out the tests and the mocks most projects keep beside their code. Intlify reads no file a pattern matches: it gives the text in it no ID, and an ID its text had before is retired by the next `intlify registry update`.

- A pattern is matched against the path of a file from the project root, such as `src/app.test.ts`. `*` matches any characters but `/`, and `**`, written between slashes or at an end, matches any number of directories, none included: `**/*.test.*` matches `src/app.test.ts` and `src/lib/date.test.mjs`, but `*.test.*` nothing under `src`. A pattern that matches a directory leaves out everything in it, so `src/fixtures` does what `src/fixtures/**` does. Every other character matches itself, in its case.
- What other tools read as a pattern of another kind, `?`, `[`, `]`, `{`, `}`, `\`, and a leading `!`, is refused, as is a pattern that starts with `/`, has a `.` or `..` directory or an empty one, holds `**` within a name, is empty, or is written twice. Each is named, with the other problems of the file.
- Exclude only what never reaches the page. A production build stops at an excluded module it bundles, as at any other that Intlify does not read (`module-unread`), and names the pattern, so that excluding a file does not hide that its text is not translated. With `stopOnWarnings: false` among the options of the plugin it goes on, and only warns. The one exception is a link under `src` that leads out of the project: Intlify stops at the link, and once a pattern excludes it, nothing tells of the text behind it, as a module outside the project is not the project's.

## Asking about every string

Intlify asks about each string of the source files that it cannot tell is text a reader sees (`text-undecided`), or about each text in it where it is markup (`markup-text-undecided`), but for one that reads as a name, as [the README](../README.md#strings-nothing-decides-about) shows, and a production build stops while one is undecided that is not [put off](./commands.md#places-that-are-put-off). `"sources": { "textCheck": "off" }` turns this off for the whole project, for one that finds such strings another way; `intlify init --no-register` writes it. Text nobody decided about is then shown as written without a word, but where Intlify knows text is shown, such as `textContent` or `alert()`, anything but a decided value still stops. Where that is put off, a string written into it later is asked about all the same, since nothing else would tell of it. So `intlify defer` puts off each string that is there with it, and with that each other of the file that reads the same: the record would not tell one written later from it.

## Falling back to another locale

A build needs a translation of each message into each requested locale, and stops at one it does not have. A locale that shares most of its wording with another, as Canadian French does with French, can take what it has no translation of from that locale instead. The profile of an application written in English says so with two members:

```json
{
  "requestedLocales": ["en", "fr", "fr-CA"],
  "messageFallback": {
    "fr-CA": ["fr", { "kind": "intent-source-locale" }]
  },
  "coverage": {
    "rules": [{ "requestedLocales": ["fr-CA"], "mode": "fallback-allowed" }]
  }
}
```

- `messageFallback` gives a requested locale an order: the locales to try in its place, first to last. Each is another requested locale or the source locale, and `{ "kind": "intent-source-locale" }` is the locale each message is written in. An order is complete. The locale itself comes before it and is not named; `fr` standing in for `fr-CA` does not bring along what `fr` itself falls back to; and no locale is tried because its name is a part of another's. The source locale is tried only where the order has it: with `"fr-CA": ["fr"]`, a build stops at a message that has no French either, rather than show it in English.
- `coverage` says which locales may use their order. `defaultMode` is for each locale no rule names: `direct-required`, as when it is left out, or `fallback-allowed`. A rule gives its `mode` to the `requestedLocales` it names. Where several rules name one locale, the rule whose locales are all among another's wins; rules that disagree with none narrower are refused, and the order they are written in never decides.

A build chooses once, for each message and locale: the translation into the locale, when there is one it can use, and otherwise the first definition its order leads to. A translation that is stale or not valid is never shown, for its own locale or for another. Where the order leads to nothing, the build stops as it does without one, and says why each locale it tried cannot stand in. The application looks nothing up when it runs. A build, the dev server, and `intlify status` say how many messages of each locale fall back and where to, and `intlify status --path <PATH>` shows which of a file or a directory do; none of them stops for it.

A message that falls back is formatted as the locale of its definition formats, its numbers, dates, and plural forms alike. French shown for `fr-CA` writes Canadian dollars as French does, `1 234,50 $CA`, and not as Canadian French does, `1 234,50 $`; translate the message into `fr-CA` where that matters. The page's `lang` names the requested locale all the same, and nothing marks a text in another language, such as English shown in a Japanese page.

To find the messages such a locale has to have of its own, translate the locale it falls back to first, and import that. The next `intlify sync` writes an optional item for each message that falls back, with the text shown in its place as the item's `current`. Fill the ones the locale words differently, and the ones with a number, an amount, or a date that `Intl` writes differently in the two locales, and leave the rest empty.

What is written of a fallback to no effect, such as an order for a locale that may not fall back, or a locale that may and has no order, is a warning of a build and of `intlify status` (`fallback_unused`).
