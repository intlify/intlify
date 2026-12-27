/**
 * @license MIT
 * @author kazuya kawaguchi (a.k.a. kazupon)
 */

/**
 * Which of the texts a page shows did not pass through Intlify, and where
 * each is.
 *
 * @module
 */

import { mayHoldTag } from './markup.ts'
import {
  attribute as valueOf,
  elementById,
  isShadowRoot,
  localName,
  nextElementSibling,
  parentElement,
  parentNode,
  previousElementSibling
} from './nodes.ts'
import { hasPassed } from './passed.ts'
import { collapsed, isReport } from './report.ts'

import type { UnlocalizedText } from './report.ts'
import type { Shown } from './shown.ts'

/** What gives the step of an element in the path to it. */
type StepOf = (element: Element) => string

/**
 * Whether a text the page shows did not pass through Intlify. What the check
 * said of another is none, where the page shows its console.
 *
 * @param shown - The text.
 * @param locale - The locale the page shows; any without it.
 * @returns Whether it did not.
 */
export function isUnlocalized(shown: Shown, locale?: string): boolean {
  return !hasPassed(shown.text, locale, mayHoldTag(shown)) && !isReport(shown.text)
}

/**
 * What finds where the texts of a page are, as long as the page does not
 * change: each through the shadow roots it is in, from the nearest element
 * that an ID finds, or from the page's `head` or `body`.
 *
 * @returns A function that gives a text with where it is, as a report says it, such as `ul#inbox > li:nth-of-type(2)`.
 */
export function locator(): (shown: Shown) => UnlocalizedText {
  const stepOf = steps()
  return ({ text, element, attribute }) => ({
    text: collapsed(text),
    element: pathOf(element, stepOf, true),
    attribute
  })
}

/**
 * What the place of a text has in common with those like it, such as the
 * other rows of a table: the names of the elements it is in.
 *
 * @param shown - The text.
 * @returns The elements, and the attribute that holds the text.
 */
export function kindOf({ element, attribute }: Shown): string {
  const path = pathOf(element, localName, false)
  return attribute === null ? path : `${path}  (${attribute})`
}

/**
 * The elements down to `element`, from the page's `head` or `body`, or from
 * a nearer one, through each shadow root it is in.
 *
 * @param element - The element.
 * @param stepOf - The step of an element that starts no path by its ID.
 * @param byId - Whether the nearest element its ID finds starts the path, which is not one that another before it shares the ID with.
 * @returns The path, as a selector but for the shadow roots in it.
 */
function pathOf(element: Element, stepOf: StepOf, byId: boolean): string {
  let root: Node = element
  for (let above = parentNode(root); above !== null; above = parentNode(above)) {
    root = above
  }
  const path: string[] = []
  for (let at: Element | null = element; at !== null; at = parentElement(at)) {
    const name = localName(at)
    const id = byId ? valueOf(at, 'id') : null
    if (id !== null && elementById(root, id) === at) {
      path.unshift(escaped(name) + selectorOf(id))
      break
    }
    path.unshift(stepOf(at))
    if (name === 'body' || name === 'head') {
      break
    }
  }
  if (isShadowRoot(root)) {
    path.unshift(pathOf(root.host, stepOf, byId), '#shadow-root')
  }
  return path.join(' > ')
}

/**
 * The name of an element as a selector holds it, such as `o\:p` for that of
 * a text pasted from a word processor.
 *
 * @param name - The name.
 * @returns The name, a backslash before each sign in it.
 */
function escaped(name: string): string {
  return name.replace(/(?![\w-])\p{ASCII}/gu, '\\$&')
}

/**
 * The part of a selector that names an element by its ID.
 *
 * @param id - The ID.
 * @returns The selector, such as `#inbox`, or `[id="1st"]` for one that a selector cannot hold as it is.
 */
function selectorOf(id: string): string {
  if (/^[\p{L}_][\p{L}\p{N}_-]*$/u.test(id)) {
    return `#${id}`
  }
  const value = id
    .replace(/["\\]/gu, '\\$&')
    // Such as a line break, which would end the value.
    .replace(/\p{Cc}/gu, one => `\\${one.codePointAt(0)?.toString(16)} `)
  return `[id="${value}"]`
}

/**
 * What finds the step of an element in its path, as long as the page does
 * not change: its name, with which one it is of those of its name in its
 * parent, unless it is the only one. The steps of all of them are found at
 * once, so that a long list is walked once.
 *
 * @returns A function that gives the step, such as `li:nth-of-type(2)`.
 */
function steps(): StepOf {
  const known = new Map<Element, string>()
  return element => {
    if (!known.has(element)) {
      for (const [name, same] of siblingsOf(element)) {
        const step = escaped(name)
        for (const [index, one] of same.entries()) {
          known.set(one, same.length === 1 ? step : `${step}:nth-of-type(${index + 1})`)
        }
      }
    }
    return known.get(element)!
  }
}

/**
 * The elements in the parent of `element`, itself among them, by their
 * names, in the order the page holds them.
 *
 * @param element - The element.
 * @returns The elements of each name.
 */
function siblingsOf(element: Element): Map<string, Element[]> {
  let first = element
  for (let at: Element | null = element; at !== null; at = previousElementSibling(at)) {
    first = at
  }
  const named = new Map<string, Element[]>()
  for (let at: Element | null = first; at !== null; at = nextElementSibling(at)) {
    const name = localName(at)
    const same = named.get(name) ?? []
    named.set(name, same)
    same.push(at)
  }
  return named
}
