/**
 * @license MIT
 * @author kazuya kawaguchi (a.k.a. kazupon)
 */

import { mf2 } from 'intlify'
import { intentNodes } from 'intlify/dom'

const help = mf2`Read the {#link}documentation{/link} or {#strong}ask us{/strong}.`

const reply = mf2`We reply within {#strong}one day{/strong}.`

/**
 * The elements the help sentences' markup becomes: a link to the
 * documentation, and an emphasis. Both sentences share this mapping; the
 * build checks that it names every markup of each, and stops if the page
 * writes one of its properties.
 */
const elements = {
  link: () => {
    const anchor = document.createElement('a')
    anchor.href = '/docs'
    return anchor
  },
  strong: () => document.createElement('strong')
}

/**
 * Show where to find help: a sentence with a link to the documentation and
 * an emphasized way to ask, and when to expect a reply. Each translation
 * places the link and the emphasis where its word order puts them; the page
 * decides which elements they are, and the text inside them stays text.
 */
export function render(): void {
  const box = document.querySelector('#help')!
  const answer = document.querySelector('#reply')!

  box.replaceChildren(intentNodes(help, elements))
  answer.replaceChildren(intentNodes(reply, elements))
}
