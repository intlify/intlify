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
