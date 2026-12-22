/**
 * @license MIT
 * @author kazuya kawaguchi (a.k.a. kazupon)
 */

/**
 * What a reader sees in a page, or is told: the text of its elements, its
 * title among them, and the value of each attribute HTML lists as
 * translatable, such as `alt`, `placeholder`, and `title`, and of each
 * `aria-` attribute that holds text, such as `aria-label`.
 *
 * What an element marked `translate="no"` holds stays as written on
 * purpose, and so do its own attributes, unless an element in it says
 * `translate="yes"`. What a `contenteditable` element or a `textarea` holds
 * is the reader's own. A run without a letter, such as `×` or `12`, reads
 * the same in every language. Open shadow roots are read as part of the
 * element they are on; closed ones and frames are not.
 *
 * @module
 */

import {
  attribute as valueOf,
  isConnected,
  isElement,
  isShadowRoot,
  isText,
  lastChild,
  localName,
  parentNode,
  previousSibling,
  shadowRoot
} from './nodes.ts'

/**
 * A text a reader sees or is told, where the page holds it.
 */
export type Shown = {
  /** The text, as the page holds it. */
  readonly text: string
  /** The element that holds it. */
  readonly element: Element
  /** The attribute that holds it, or `null` for the element's own text. */
  readonly attribute: string | null
  /** The node of the element's own text that holds it, or the element for an attribute. */
  readonly node: Node
}

/** A letter of any script, as opposed to a digit, a mark, or a sign. */
const LETTER = /\p{Alphabetic}/u

/**
 * The elements whose content is no text of the page: what runs or styles
 * it, what only a browser without scripts, frames, or plug-ins shows, what
 * the reader types, what a drawing or a formula says of itself to other
 * programs, and what the dev server and its type checker put on the page.
 */
const SILENT = new Set([
  'annotation',
  'annotation-xml',
  'iframe',
  'metadata',
  'noembed',
  'noframes',
  'noscript',
  'script',
  'style',
  'textarea',
  'vite-error-overlay',
  'vite-plugin-checker-overlay'
])

/** The attributes a reader is told on every element. */
const TOLD = [
  'title',
  'aria-description',
  'aria-label',
  'aria-placeholder',
  'aria-roledescription',
  'aria-valuetext'
]

/** The attributes a reader is told on the elements of one name. */
const TOLD_ON: ReadonlyMap<string, readonly string[]> = new Map([
  ['a', ['download']],
  ['area', ['alt', 'download']],
  ['img', ['alt']],
  ['input', ['alt', 'placeholder']],
  ['optgroup', ['label']],
  ['option', ['label']],
  ['textarea', ['placeholder']],
  ['th', ['abbr']],
  ['track', ['label']]
])

/** The kinds of `input` whose value is the name of a button. */
const BUTTONS = new Set(['button', 'reset', 'submit'])

/**
 * The names and the properties of a `meta` whose content a search engine or
 * a shared link shows.
 */
const SHOWN_META = {
  name: new Set([
    'application-name',
    'apple-mobile-web-app-title',
    'description',
    'keywords',
    'twitter:description',
    'twitter:title'
  ]),
  property: new Set([
    'og:description',
    'og:site_name',
    'og:title',
    'twitter:description',
    'twitter:title'
  ])
}

/** Every attribute that may hold a text a reader is told. */
export const TOLD_ATTRIBUTES: readonly string[] = [
  ...new Set([...TOLD, ...[...TOLD_ON.values()].flat(), 'content', 'value'])
]

/**
 * Every attribute that holds no such text, and decides whether what the
 * element holds is read, or which of its attributes a reader is told.
 */
export const DECIDING_ATTRIBUTES: readonly string[] = [
  'contenteditable',
  'name',
  'property',
  'translate',
  'type'
]

/**
 * Whether a text holds a letter, so that it reads otherwise in another
 * language.
 *
 * @param text - The text.
 * @returns Whether it does.
 */
export function hasLetter(text: string): boolean {
  return LETTER.test(text)
}

/**
 * Each text a reader sees or is told in `node`: in the elements it holds
 * and, for an element, in its own attributes, in the order the page holds
 * them. None for a node in an element that is not read.
 *
 * @param node - A document, an element, a text node, or a shadow root.
 * @param onRoot - Called with each open shadow root, before it is read.
 * @param done - The nodes read already, which are not read again; this adds those it reads.
 * @returns The texts.
 */
export function shownIn(
  node: Node,
  onRoot: (root: ShadowRoot) => void = () => {},
  done: Set<Node> = new Set()
): Shown[] {
  const found: Shown[] = []
  const translated = done.has(node) ? undefined : translatedAround(node)
  if (translated !== undefined) {
    const above = holderOf(node)
    const holder = above !== null && isShadowRoot(above) ? above.host : above
    // The elements of a page may be nested deeper than calls can be.
    const rest: Unread[] = [{ node, holder, translated }]
    for (let next = rest.pop(); next !== undefined; next = rest.pop()) {
      if (!done.has(next.node)) {
        done.add(next.node)
        read(next, { rest, found, onRoot })
      }
    }
  }
  return found
}

/**
 * The text of one attribute of `element`, when a reader is told it.
 *
 * @param element - The element.
 * @param attribute - The attribute's name.
 * @returns The text, or `undefined` for an attribute no reader is told, one without a letter, or one of an element that is not read.
 */
export function toldBy(element: Element, attribute: string): Shown | undefined {
  const around = translatedAround(element)
  return around !== undefined &&
    (translationOf(element) ?? around) &&
    attributesOf(element).includes(attribute)
    ? attributeOf(element, attribute)
    : undefined
}

/**
 * A text as the page holds it now.
 *
 * @param shown - The text, as it was when it was read.
 * @returns What is where it was, or `undefined` once that is gone from the page, or is read no more.
 */
export function shownNow({ element, attribute, node }: Shown): Shown | undefined {
  if (!isConnected(node)) {
    return undefined
  }
  return attribute === null ? shownIn(node)[0] : toldBy(element, attribute)
}

/**
 * Whether what is right in a node's parent is translated, as the elements
 * around it say.
 *
 * @param node - The node.
 * @returns Whether it is, or `undefined` in an element whose content is not read.
 */
function translatedAround(node: Node): boolean | undefined {
  let translated: boolean | undefined
  for (let above = holderOf(node); above !== null; above = holderOf(above)) {
    if (isElement(above)) {
      if (isSilent(above)) {
        return undefined
      }
      translated ??= translationOf(above)
    }
  }
  return translated ?? true
}

/** A node {@link shownIn} has still to read. */
type Unread = {
  /** The node. */
  readonly node: Node
  /** What it is in; for what is right in a shadow root, the element that is on. */
  readonly holder: Node | null
  /** Whether what is right in that is translated. */
  readonly translated: boolean
}

/** What {@link shownIn} has still to read, what it found so far, and who it tells of a shadow root. */
type Reading = {
  /** The nodes to read, the next one at the end. */
  readonly rest: Unread[]
  /** The texts found. */
  readonly found: Shown[]
  /** Called with each open shadow root, before it is read. */
  readonly onRoot: (root: ShadowRoot) => void
}

/**
 * Read a node, and leave what it holds to be read next.
 *
 * @param unread - The node, and what it is in.
 * @param reading - What was found so far and what is still to be read, which this adds to.
 */
function read({ node, holder, translated }: Unread, { rest, found, onRoot }: Reading): void {
  if (isText(node)) {
    const text = node.data
    if (translated && hasLetter(text) && holder !== null && isElement(holder)) {
      found.push({ text, element: holder, attribute: null, node })
    }
    return
  }
  let own = translated
  let root: ShadowRoot | null = null
  if (isElement(node)) {
    own = translationOf(node) ?? translated
    if (own) {
      for (const attribute of attributesOf(node)) {
        const told = attributeOf(node, attribute)
        if (told !== undefined) {
          found.push(told)
        }
      }
    }
    if (isSilent(node)) {
      return
    }
    root = shadowRoot(node)
  }
  const holds = isShadowRoot(node) ? holder : node
  for (let child = lastChild(node); child !== null; child = previousSibling(child)) {
    rest.push({ node: child, holder: holds, translated: own })
  }
  if (root !== null) {
    onRoot(root)
    rest.push({ node: root, holder: node, translated: own })
  }
}

/**
 * The attributes of `element` that hold a text a reader is told, whether it
 * has them or not.
 *
 * @param element - The element.
 * @returns Their names.
 */
function attributesOf(element: Element): readonly string[] {
  return toldOn(localName(element), attribute => valueOf(element, attribute))
}

/**
 * The attributes that hold a text a reader is told on an element of one
 * name, whether it has them or not.
 *
 * @param name - The element's name.
 * @param value - What gives the value of one of its attributes, or nothing when it has none.
 * @returns Their names.
 */
export function toldOn(
  name: string,
  value: (attribute: string) => string | null | undefined
): readonly string[] {
  const given = (attribute: string): string => (value(attribute) ?? '').toLowerCase()
  if (name === 'input' && BUTTONS.has(given('type'))) {
    return [...TOLD, 'alt', 'placeholder', 'value']
  }
  if (name === 'meta') {
    return SHOWN_META.name.has(given('name')) || SHOWN_META.property.has(given('property'))
      ? [...TOLD, 'content']
      : TOLD
  }
  const more = TOLD_ON.get(name)
  return more === undefined ? TOLD : [...TOLD, ...more]
}

/**
 * The text of an attribute of `element`, when it holds a letter.
 *
 * @param element - The element.
 * @param attribute - The attribute's name.
 * @returns The text, or `undefined`.
 */
function attributeOf(element: Element, attribute: string): Shown | undefined {
  const text = valueOf(element, attribute)
  return text !== null && hasLetter(text) ? { text, element, attribute, node: element } : undefined
}

/**
 * Whether what `element` holds is not read: it is no text of the page, or
 * the reader edits it.
 *
 * @param element - The element.
 * @returns Whether it is not.
 */
function isSilent(element: Element): boolean {
  const editable = valueOf(element, 'contenteditable')?.toLowerCase()
  return (
    SILENT.has(localName(element)) ||
    editable === '' ||
    editable === 'true' ||
    editable === 'plaintext-only'
  )
}

/**
 * What the `translate` attribute of `element` says, as HTML reads it.
 *
 * @param element - The element.
 * @returns Whether its text is translated, or `undefined` when it leaves that to the element it is in.
 */
function translationOf(element: Element): boolean | undefined {
  const value = valueOf(element, 'translate')?.toLowerCase()
  if (value === '' || value === 'yes') {
    return true
  }
  return value === 'no' ? false : undefined
}

/**
 * What holds `node`: its parent, or the element a shadow root is on.
 *
 * @param node - The node.
 * @returns What holds it, or `null` at the top.
 */
function holderOf(node: Node): Node | null {
  return isShadowRoot(node) ? node.host : parentNode(node)
}
