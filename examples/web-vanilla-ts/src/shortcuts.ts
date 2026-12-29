/**
 * @license MIT
 * @author kazuya kawaguchi (a.k.a. kazupon)
 */

import { intent } from 'intlify'

/**
 * Show the keyboard shortcut of the page, drawn as markup. Each text in it is
 * a message in its place, that of an attribute too, and what holds no letter
 * stays as it is.
 */
export function render(): void {
  const panel = document.querySelector('#shortcuts')!

  panel.innerHTML = `
    <h2>${intent('Keyboard shortcuts')}</h2>
    <dl>
      <dt><kbd title="${intent('Slash')}">/</kbd></dt>
      <dd>${intent('Find a message')}</dd>
    </dl>`
}
