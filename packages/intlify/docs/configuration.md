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
| `requestedLocales` | The locales the application is built for, the source locale among them. |
| `defaultRequestedLocale` | One of `requestedLocales`. Nothing else reads it yet. |
| `defaultSourceLocale` | The locale UI text is written in. |

A profile needs all five. It may also declare `policies`, `targetProfiles`, `deploymentGroups`, `coverage`, `delivery`, `localeNegotiation`, and `messageFallback`, which nothing reads yet; any other member is refused. A build and `intlify status` warn of `messageFallback` and `coverage` (`config_unread`), which would change what a build selects: a build uses only the direct translation of each message into each requested locale. Every problem of the file is reported at once. A locale is checked for its form only, so `jp` is taken as written.

The registry keeps `projectId` and `selectionScope` from when it is made, and `defaultSourceLocale` from the first `intlify registry update`: changing one after that stops the commands until the old value is back. Otherwise remove `.intlify/registry` beside the configuration file and run `intlify registry init` and then `intlify registry update`, each with the `--config` and `--profile` you give the other commands; they give every message a new ID, so no translation in `.intlify/store` applies any more. A locale may be added to `requestedLocales` at any time: `intlify sync` then lists every message to translate into it.
