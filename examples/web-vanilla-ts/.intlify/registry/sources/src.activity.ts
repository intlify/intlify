/**
 * @license MIT
 * @author kazuya kawaguchi (a.k.a. kazupon)
 */

import { intent } from 'intlify'

import type { DateTime } from 'intlify'

/**
 * Show when the document was last updated and when it is due. The update
 * is an instant, shown in the Localizer's time zone; the due date has no
 * time zone, so it reads the same in every one.
 *
 * @param updated - When the document was last updated.
 * @param due - The day the document is due.
 */
export function render(updated: DateTime, due: DateTime): void {
  const changed = document.querySelector('#updated')!
  const deadline = document.querySelector('#due')!

  changed.textContent = intent('Updated {$when :datetime}', { when: updated })
  deadline.textContent = intent('Due {$due :date length=long}', { due })
}
