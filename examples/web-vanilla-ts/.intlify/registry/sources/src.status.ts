/**
 * @license MIT
 * @author kazuya kawaguchi (a.k.a. kazupon)
 */

import { intent, mf2, noIntent } from 'intlify'

const syncing = mf2`Syncing…`
const synced = mf2`All changes saved`

/** What the status says, formatted once for each Localizer. */
const said = { saving: intent(syncing), saved: intent(synced) }

/**
 * Write the save state, and name the box that switches it. Each element
 * chooses its text by the state in its own way: a literal per branch,
 * `intent()` choosing a declared message, an `intent()` branch beside an
 * empty one, and the server's own text, which is not translated, beside a
 * literal.
 *
 * @param pending - Whether changes are being saved.
 * @param detail - What the server says while it saves them.
 */
export function render(pending: boolean, detail: string): void {
  const label = document.querySelector('#pending-label')!
  const badge = document.querySelector('#badge')!
  const status = document.querySelector('#status')!
  const hint = document.querySelector('#hint')!
  const note = document.querySelector('#note')!

  label.textContent = 'Saving changes'
  badge.textContent = pending ? 'Busy' : 'Ready'
  status.textContent = pending ? said.saving : said.saved
  hint.textContent = pending ? intent('Please wait') : ''
  note.textContent = pending ? noIntent(detail, 'Server-provided text') : 'Done'
}
