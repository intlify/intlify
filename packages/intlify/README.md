# intlify

Write the UI text of an application in its source, and let Intlify localize it.

This package stays private while Intlify is experimental. Its root entry exports only the authoring intrinsics `intent`, `mf2`, and `noIntent`. A build integration replaces every call to them and removes the import, so none of them runs in an application; calling one that was not replaced throws.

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

The source message decides which parameters are numbers: pass a finite `number` to a placeholder the message formats with `:number` or `:integer`, and a string to any other. A translation keeps those kinds but chooses its own forms; Russian, for example, adds `few` and `many`. Numbers are written, and forms chosen, with the browser's `Intl.NumberFormat` and `Intl.PluralRules` for the locale the message is written in. Each is created the first time a message uses it, and the modules of every locale share it. That locale has to be one `Intl` accepts, such as `en` or `en-x-demo` but not `x-demo`; the build stops at a message whose locale it would refuse.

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

Without `errors`, the build decides: the dev server, and the tests run on it, throw, and a production build (`vite build`) reports, whatever its mode. Giving `onError` does not change that. A `MessageError` holds the MF2 error type (`unresolved-variable`, `bad-operand`, `bad-selector` or `unsupported-operation`, when the browser's `Intl` cannot create what the message asks for), the parameter, the locale, and the number the build gave the call, never the value. A failure is reported once for each expression that reads the value, so a declaration that fails is reported once, and a value only an unchosen variant reads fails nothing. Parameters that do not fit the message, such as a name it does not take, one it needs left out, or something other than a plain object, throw either way.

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

Assigned to an element the build can follow from `document.querySelector()` or `document.createElement()`, each branch may be a string, `intent()`, `noIntent()` or another such conditional. A branch holding any other value, such as `error.message`, stops the build there until it is excluded with `noIntent()`. `intent()` may choose among `mf2` messages declared in the same module, which have to take the same parameters. The build never evaluates the condition: it stays in the application and chooses at run time. An empty string clears the text and is not a message.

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

## Warnings

What stops nothing is reported as a warning, each at its place: by `intlify identity update` and `intlify identity confirm` on standard error, by the dev server in its log, and by a build through Vite's warnings.
