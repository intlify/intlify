/**
 * @license MIT
 * @author kazuya kawaguchi (a.k.a. kazupon)
 */

import { intent, noIntent } from 'intlify'

import { greeting } from './messages'

/**
 * Write the page's text for a signed-in user.
 *
 * @param name - The name the greeting addresses.
 */
export function render(name: string): void {
  const save = document.querySelector('#save')!
  const heading = document.querySelector('#heading')!
  const first = document.querySelector('#first')!
  const brand = document.querySelector('#brand')!

  save.textContent = 'Save'
  heading.textContent = intent('Welcome')
  first.textContent = intent(greeting, { name })
  brand.textContent = noIntent('Intlify', 'Product name')
}
