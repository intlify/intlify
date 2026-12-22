# Intlify for coding agents

Intlify localizes an application's UI text when it builds, through its Vite plugin `intlify/vite`; for now it builds only with Vite, Vite+ included. The UI text is written in the source, in the source locale, and the build compiles each message into every requested locale. There are no translation keys or catalogs to keep. This guide is the short form of [README.md](./README.md); read the README for any detail.

## Writing UI text

- Write the text where it is shown, in the source locale. Never add keys, catalogs, JSON resources, or a `t()` function.
- A string literal is localized as it is only where Intlify follows it: written to `textContent`, `innerText`, `ariaLabel`, `title`, `placeholder`, or `alt`, or set with `setAttribute()` as the `aria-label`, `title`, `placeholder`, or `alt` attribute, of an element from `document.querySelector('…')`, `document.getElementById('…')`, or `document.createElement('…')`, written to directly or through a `const`, in the function that found or made it.
- Write any other UI text with `intent()` from `intlify`. Text written through `innerHTML`, `append()`, `insertAdjacentText()`, `document.createTextNode()`, `document.title`, an `aria-` attribute other than `aria-label`, or `alert()`, or to an element Intlify does not follow, such as one reached through an object, an array, or a parameter, is not localized unless it is an `intent()`. `intlify registry update` warns of such places (`text-unfollowed`, `receiver-unproven`), but not of `ariaLabel`, `title`, `placeholder`, or `alt` written to an element reached through an object, an array, or a parameter, so write those with `intent()` too. Act on every warning: write UI text with `intent()`, or keep the text with `noIntent()`.
- Put text and values in one message with placeholders: `intent('Hello, {$name}!', { name })`. Never join text with `+` or a template literal.
- Write numbers, plural forms, currencies, and dates in MF2: `{$count :number}`, `.match`, `{$price :currency currency=USD}`, `{$date :date length=long}`. Declare a long message once with `` mf2`…` `` and use it with `intent(declaration, parameters)`.
- Write a sentence that holds a link or other markup with `intentNodes()` from `intlify/dom`: ``intentNodes(mf2`Read the {#link}guide{/link}.`, { link: () => anchor })``, and put the nodes in the element with `replaceChildren()`.
- Keep text that must not be translated, such as a brand name, with `noIntent('Acme Mail', 'Brand name')`; the reason is required.
- Text in `index.html`, such as its `<title>`, is not localized, and is warned of (`page-text`). Write UI text from code instead, such as `document.title = intent('Inbox')`, and mark text that stays as written in every locale, such as a language's own name in a language switcher, with `translate="no"` on its element.
- Code that formats a message runs inside a function. The entry module creates a Localizer with `createLocalizer({ locale })` from `intlify/runtime` and calls what it gets from `localizer.instantiate(module)`. It also sets `document.documentElement.lang` to that locale, so that the browser and assistive technology read the page in it. A statement at the top of a module that formats a message stops the build.

## The commands

Run them from the directory of `intlify.config.json`, or name that directory with `--cwd`. `intlify <command> --help` shows what a command takes. Without `--json`, what a command did, its errors, and what to run next are on standard error. Each takes `--json`; pass it when you act on the result. It then writes one JSON document on standard output when it succeeds, and one on standard error when it fails, with the `reason`, the `issues` to fix (each with its `message`, and a diagnostic's with its `fix` and `place` too), and `next`, the commands to run. Run an entry of `next` by its `argv` when its `when` applies. Exit code `2` means input is missing or a choice is needed; `1` means something must be fixed.

1. `intlify init`, once, writes the configuration and an empty registry. Name the locale UI text is written in with `--source-locale` (`en` by default), and the locales to translate it into with `--target-locale`, separated by commas (`--target-locale ja,fr`). To translate into another locale later, add it to `requestedLocales` in the configuration and go on from step 3.
2. After editing UI text, run `intlify registry update`.
   - When it stops at blocking diagnostics, fix each at the place it names, as its `fix:` line says. [docs/diagnostics.md](./docs/diagnostics.md) lists every code.
   - When it stops because an edit may have moved a message, run one of the `intlify registry confirm` commands it prints: `--continue` when the message moved or only changed, `--allocate` when it is a new one.
3. To translate, run `intlify sync`, then edit `.intlify/work-set.json` (running `intlify sync` again keeps what you filled): fill each item's `candidate` with the translation in MF2, using the parameters of its `source`. A translation may choose its own plural forms, and need not repeat the source's `.input` or `.match`; a `.match` it writes needs its selector declared, such as with `.input {$count :number}`. Change no other field. A candidate of several lines, such as one with `.match`, is one JSON string with each line break written as `\n`, as in `source`. An item whose `source` is `.input {$count :number}\n.match $count\n0 {{No messages}}\none {{{$count} message}}\n* {{{$count} messages}}` is filled in Japanese, which has no `one` form, as `"candidate": ".input {$count :number}\n.match $count\n0 {{メッセージはありません}}\n* {{{$count} 件のメッセージ}}"`; the README shows the whole item. Then run `intlify import`. When it refuses, fix each item it names and run it again; it imports nothing until every item is right.
   - An item's `previous` is the translation from before its message changed: start from it.
   - An item with `"optional": true` may stay empty: its locale then falls back, to its `current` or to the translation you fill in for another locale in the same work set. Fill it only where the locale needs a wording of its own.
   - To change a translation there is, never edit the Store. Run `intlify sync --revise <PLACE>` with the place `intlify status` shows for the message. It adds an optional item for each locale the message is translated into. Fill the `candidate` of each locale to change, and of each item that is not optional, and run `intlify import`.
4. Build for production. The build stops while a translation it needs is missing, stale (the message changed since it was translated; translate it again), or not valid, and names each by its message and locale. It writes `intlify-release.json` beside its output; `intlify release verify <dir>` checks a copy of the output, such as a deployment, against it.
5. `intlify status` shows each message, its ID, and the state of its translation into each requested locale, whenever you need to know what is left. `intlify status --check` exits `1` while a production build would stop for a translation that is missing, stale, or not valid, or a warning other than `fallback_unused` remains; with `--json`, its `issues` name each translation. A message in `fallback` passes, since the configuration lets another locale's text stand in for its own: to find those without a translation of their own, read the states, not the exit code.

## Checking the result

- `intlify status --check` exits `0`, and a production build passes.
- Open the page in each requested locale and read its text. Every placeholder's value is wrapped in U+2068 and U+2069, so compare displayed text with them removed.
- `intlify registry update` reports no warning you have not acted on. A warning names text left as written; text in `index.html` is warned of until it is written from code or marked `translate="no"`, and text in another HTML file, a `data-` attribute, or a field's `value` is not read at all.

## Do not

- Edit anything under `.intlify/registry/` or `.intlify/store/` by hand.
- Change `projectId`, `selectionScope`, or `defaultSourceLocale` in the configuration after the registry is made.
- Commit `.intlify/work-set.json`. Commit the configuration, `.intlify/registry/`, and `.intlify/store/`.
