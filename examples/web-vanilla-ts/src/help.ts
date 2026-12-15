/**
 * @license MIT
 * @author kazuya kawaguchi (a.k.a. kazupon)
 */

import { mf2 } from 'intlify'
import { intentNodes } from 'intlify/dom'

const help = mf2`Read the {#link}documentation{/link} or {#strong}ask us{/strong}.`

/**
 * Show where to find help: a sentence with a link to the documentation and
 * an emphasized way to ask. Each translation places the link and the
 * emphasis where its word order puts them; the page decides which elements
 * they are, and the text inside them stays text.
 */
export function render(): void {
  const box = document.querySelector('#help')!

  box.replaceChildren(
    intentNodes(help, {
      link: () => {
        const anchor = document.createElement('a')
        anchor.href = '/docs'
        return anchor
      },
      strong: () => document.createElement('strong')
    })
  )
}
