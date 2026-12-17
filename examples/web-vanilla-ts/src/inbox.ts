/**
 * @license MIT
 * @author kazuya kawaguchi (a.k.a. kazupon)
 */

import { intent, mf2 } from 'intlify'

/* @intlify { "description": "How many messages the inbox holds" } */
const inboxCount = mf2`.input {$count :number}
.match $count
0 {{No messages}}
one {{{$count} message}}
* {{{$count} messages}}`

/** The most messages the count says; a larger count says this many. */
const SHOWN = 9999

/**
 * `count`, but no more than the count says.
 *
 * @param count - How many messages the inbox holds.
 * @returns The count to show.
 */
function shown(count: number): number {
  return Math.min(count, SHOWN)
}

/**
 * How many messages the inbox holds, as the sentence the inbox shows.
 *
 * @param count - How many messages the inbox holds.
 * @returns The sentence, in the Localizer's locale.
 */
export function countLabel(count: number): string {
  return intent(inboxCount, { count: shown(count) })
}

/**
 * Write how many messages the inbox holds and how much space they use, and
 * name the input the count comes from.
 *
 * @param count - How many messages there are.
 * @param size - Their size in megabytes.
 */
export function render(count: number, size: number): void {
  const label = document.querySelector('#count-label')!
  const inbox = document.querySelector('#inbox')!
  const usage = document.querySelector('#usage')!

  label.textContent = 'Message count'

  inbox.textContent = countLabel(count)
  usage.textContent = intent(
    '{$size :number minimumFractionDigits=1 maximumFractionDigits=1} MB used',
    { size }
  )
}
