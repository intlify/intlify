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

  inbox.textContent = intent(inboxCount, { count })
  usage.textContent = intent(
    '{$size :number minimumFractionDigits=1 maximumFractionDigits=1} MB used',
    { size }
  )
}
