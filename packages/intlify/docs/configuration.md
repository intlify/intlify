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
| `requestedLocales` | The locales the application is built for, each named once, the source locale among them. |
| `defaultRequestedLocale` | One of `requestedLocales`. Nothing else reads it yet. |
| `defaultSourceLocale` | The locale UI text is written in. |
| `messageFallback` | The locales to try, in order, in the place of a requested locale. Left out, there are none. |
| `coverage` | Which requested locales may fall back to those. Left out, none may. |

A profile needs the five from `projectId` to `defaultSourceLocale`; the last two are about [falling back to another locale](#falling-back-to-another-locale). It may also declare `policies`, `targetProfiles`, `deploymentGroups`, `delivery`, and `localeNegotiation`, which nothing reads yet; any other member is refused. Every problem of the file is reported at once. A locale is checked for its form only, so `jp` is taken as written.

The registry keeps `projectId` and `selectionScope` from when it is made, and `defaultSourceLocale` from the first `intlify registry update`: changing one after that stops the commands until the old value is back. Otherwise remove `.intlify/registry` beside the configuration file and run `intlify registry init` and then `intlify registry update`, each with the `--config` and `--profile` you give the other commands; they give every message a new ID, so no translation in `.intlify/store` applies any more. A locale may be added to `requestedLocales` at any time: `intlify sync` then lists every message to translate into it.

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

A build chooses once, for each message and locale: the translation into the locale, when there is one it can use, and otherwise the first definition its order leads to. A translation that is stale or not valid is never shown, for its own locale or for another. Where the order leads to nothing, the build stops as it does without one, and says why each locale it tried cannot stand in. The application looks nothing up when it runs. A build, the dev server, and `intlify status` say how many messages of each locale fall back and where to, and `intlify status` names each; none of them stops for it.

A message that falls back is formatted as the locale of its definition formats, its numbers, dates, and plural forms alike. French shown for `fr-CA` writes Canadian dollars as French does, `1 234,50 $CA`, and not as Canadian French does, `1 234,50 $`; translate the message into `fr-CA` where that matters. The page's `lang` names the requested locale all the same, and nothing marks a text in another language, such as English shown in a Japanese page.

To find the messages such a locale has to have of its own, translate the locale it falls back to first, and import that. The next `intlify sync` writes an optional item for each message that falls back, with the text shown in its place as the item's `current`. Fill the ones the locale words differently, and the ones with a number, an amount, or a date that `Intl` writes differently in the two locales, and leave the rest empty.

What is written of a fallback to no effect, such as an order for a locale that may not fall back, or a locale that may and has no order, is a warning of a build and of `intlify status` (`fallback_unused`).
