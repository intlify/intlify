/**
 * @license MIT
 * @author kazuya kawaguchi (a.k.a. kazupon)
 */

import { intent, mf2, noIntent } from 'intlify'

import type { Amount } from 'intlify'

/* @intlify { "description": "Who else is viewing the invoice, with the first viewer named" } */
const viewers = mf2`.input {$count :integer}
.local $others = {$count :offset subtract=1}
.match $count $others
0 * {{No one is viewing this invoice.}}
1 * {{{$name} is viewing this invoice.}}
* one {{{$name} and {$others} other person are viewing this invoice.}}
* * {{{$name} and {$others} other people are viewing this invoice.}}`

/**
 * Show the plan's price in the currency the account pays in, its discount,
 * and who is viewing the invoice.
 *
 * @param price - The price, with its currency.
 * @param discount - The discount, as a fraction: `0.15` for 15%.
 * @param count - How many people are viewing the invoice.
 */
export function render(price: Amount, discount: number, count: number): void {
  const total = document.querySelector('#price')!
  const off = document.querySelector('#discount')!
  const watching = document.querySelector('#viewers')!

  total.textContent = intent('Price: {$price :currency}', { price })
  off.textContent = intent('{$discount :percent} off', { discount })
  watching.textContent = intent(viewers, { count, name: noIntent('Ada', 'A user name') })
}
