/**
 * @license MIT
 * @author kazuya kawaguchi (a.k.a. kazupon)
 */

/**
 * The texts of a value that is set as HTML, as the page holds them.
 *
 * Which elements a page makes of HTML is up to the element it is set in, and
 * to those that are open there: a paragraph takes no row, and a row takes no
 * text. What is a tag in it, and what is text, hardly is. So no element is
 * made of it here: each text is given as it is between two tags, and one that
 * a page makes of several, where it leaves out the tags, is known by them.
 *
 * @module
 */

import { localName } from './nodes.ts'
import { hasLetter, TOLD_ATTRIBUTES, toldOn } from './shown.ts'
import { countUpTo } from './sorted.ts'

import type { Shown } from './shown.ts'

/** What lets a page that takes only trusted HTML take a string. */
type HTMLPolicy = { createHTML(source: string): string }

/** What starts a tag or a comment in HTML. */
const START = /<[!/?a-z]/iu

/** What a page may read otherwise in HTML: a `<`, which may part a text, or the start of a character reference. */
const MARKUP = /<|&[#a-z]/iu

/**
 * What a text starts with that is HTML from within a tag on: the value of an
 * attribute, the end of one with that of the tag right after it, or the end of
 * a tag that a slash closes. What ends a value that came before may have names
 * between it and the end of the tag. A `>` after anything else is no such end,
 * since a plain text has one too, as `Settings > Privacy` and `> Privacy` do: a
 * text of markup that has one comes with the start of its tag.
 */
const REST_OF_TAG = /^(?:[\s\0]*\/>|["'](?:\s[^<>"']*)?>|[^<>]*(?:=["']|["'](?:>|\s*\/>)))/u

/** What may come before such a text in its tag: another attribute, or the start of a value. */
const STARTS_OF_TAG = ['<x-x ', '<x-x title="', "<x-x title='"]

/** What starts a text in a drawing in which a tag is text. */
const CDATA = '<![CDATA['

/**
 * What parts two texts: a tag up to the first letter of its name, with the
 * slash of one that ends an element and that letter apart; {@link CDATA}, or
 * what ends that; what starts a comment, or what a page takes for one, apart;
 * or a `<` that starts none of these, where Safari parts a text of a shadow
 * root written in HTML. A U+0000 is the first letter of a name too, as the
 * source may leave all of one to a value.
 */
const TAG = /<(\/?)([A-Za-z\0])|<!\[CDATA\[|\]\]>|<\/>|<(!--|[!?]|\/[^A-Za-z>])?/gu

/** What the name of a tag has that may be one of an element of the page's own. */
const OWN_NAME = /[-\0]/u

/**
 * What parts two texts where happy-dom reads HTML, as it does in tests: a `<`
 * before most signs starts a tag there, and a `>` that ends none ends a text.
 */
const HAPPY_DOM_TAG = /<[^\s/!>?]+|<\/[^\s/!>?]+\s*>|<[!?]|--!?>|>/gu

/** What ends a comment, and what a page takes for one. */
const COMMENT_END = /--!?>|-?>(?<=<!---?>)/gu
const OTHER_END = />/gu

/** What parts the names and the values in a tag, and what ends each. */
const SPACES = '\t\n\f\r '
const GAP = `${SPACES}/`
const NAME_END = `${SPACES}/>`
const ATTRIBUTE_END = `${SPACES}/>=`
const VALUE_END = `${SPACES}>`

/**
 * The elements a reader sees in which a tag is text, and {@link CDATA}, with
 * how that text is written.
 */
const HOLDS_TAGS: ReadonlyMap<string, 'raw' | 'text'> = new Map([
  ['plaintext', 'raw'],
  ['title', 'text'],
  ['xmp', 'raw'],
  [CDATA, 'raw']
])

/** The elements in which a tag is text, and that hold no text of the page. */
const HIDDEN: ReadonlySet<string> = new Set([
  'iframe',
  'noembed',
  'noframes',
  'script',
  'style',
  'textarea'
])

/**
 * What ends each text in which a tag is text. What a `<noscript>` holds is
 * one where scripts run, and none in a template.
 */
const ENDS: ReadonlyMap<string, RegExp> = new Map([
  ...['noscript', 'title', 'xmp', ...HIDDEN].map((name): [string, RegExp] => [
    name,
    new RegExp(String.raw`</${name}(?=[\t\n\f\r />])`, 'giu')
  ]),
  ['plaintext', /$/gu],
  [CDATA, /\]\]>/gu]
])

/**
 * What may refer to a character: its number, which is apart, or its name,
 * with the sign after that which keeps it from being one in the value of an
 * attribute.
 */
const REFERENCE = /&#(?:x([\da-f]+)|(\d+));?|&[a-z][\da-z]*;?=?/giu

/** What refers to a character by one of the names HTML itself needs, and what each of those refers to. */
const NEEDED = /&(amp|apos|gt|lt|nbsp|quot);/iu
const NAMED: Readonly<Record<string, string>> = {
  amp: '&',
  apos: "'",
  gt: '>',
  lt: '<',
  nbsp: '\u00A0',
  quot: '"'
}

/** How many references are remembered at most. */
const REMEMBERED = 1000

/** A part of HTML. */
type Part = {
  /**
   * What it is: a text, one in which a character reference is text too, the
   * value of an attribute, or one in which a tag the page writes next may be
   * text.
   */
  readonly kind: 'open' | 'raw' | 'text' | 'value'
  /** Where it starts. */
  readonly from: number
  /** The part, as it is written. */
  readonly written: string
}

/** How a page reads a reference to a character: in a text, and in the value of an attribute. */
type Read = Readonly<Record<'text' | 'value', string>>

/** A text, and what of it is its own. */
export type Made = {
  /** The text. */
  readonly text: string
  /**
   * The text with spaces for the values it was made with, such as a name, in
   * as many lines, or nothing where all of it is one.
   */
  readonly own: string
}

/** What a page holds of HTML that may not be whole, as an answer is not that is still coming. */
type Held = {
  /** The texts. */
  readonly texts: readonly Made[]
  /** The last line of each start of it that a page held before, which may have gone on since. */
  readonly ends: readonly Made[]
  /**
   * Whether a tag the page writes after it, or after one of those starts, may
   * be text: it stops in a tag, a value of which may go on with that, or in
   * an element that {@link HOLDS_TAGS | holds it as text}.
   */
  readonly takesTags: boolean
}

/** What each reference that the page was asked of refers to. */
const referred = new Map<string, Read>()

/** The page's own policy, once a reference has been read. */
let policy: HTMLPolicy | undefined

/** The page that refused to have one read, which is not asked again; none where there is no page. */
let refused: Document | undefined

/**
 * What {@link Made.own} has for a value: as many spaces as that has code
 * units, in as many lines.
 *
 * @param value - The value.
 * @returns The spaces.
 */
export function blank(value: string): string {
  // A part of a line at a time: a pattern that takes all of a line fails on
  // one of some millions, such as a picture in a URL.
  return value.replace(/[^\r\n\0]{1,1000}/gu, part => ' '.repeat(part.length))
}

/**
 * Whether a text may be HTML, so that it reads otherwise when it is set as it.
 *
 * @param text - The text.
 * @returns Whether it may.
 */
export function mayBeMarkup(text: string): boolean {
  return MARKUP.test(text) || (isHappyDOM() && text.includes('>'))
}

/**
 * Whether a text holds what a tag or a comment starts with.
 *
 * @param text - The text.
 * @returns Whether it does.
 */
export function holdsTag(text: string): boolean {
  return START.test(text)
}

/**
 * A text with the start of the tag it may be from within, as markup is that
 * the code adds to what it has, such as the `">Open</b>` of `html += '">Open</b>'`.
 * An element of the page's own stands for any other, since each text it may be
 * told is one of an attribute.
 *
 * @param text - The text.
 * @returns The HTML for each way the tag may have started, or none for a text that is from no tag.
 */
export function withTag(text: string): string[] {
  return REST_OF_TAG.test(text) ? STARTS_OF_TAG.map(start => start + text) : []
}

/**
 * Whether a tag in HTML may be text where the page holds `shown`: in the
 * value of an attribute, and in an element that {@link HOLDS_TAGS | holds it as text}.
 * In any other, a tag starts or ends an element, but for one in what a
 * drawing marks as `CDATA`, which is rare enough to leave out.
 *
 * @param shown - The text, with where it is.
 * @returns Whether it may.
 */
export function mayHoldTag({ element, attribute }: Shown): boolean {
  return attribute !== null || HOLDS_TAGS.has(localName(element))
}

/**
 * What a page holds of `source` once it is set as HTML, alone or with HTML of
 * the page's own after it, as a cursor after an answer that is still coming:
 * that ends a tag that is not whole, so that its attributes are told.
 *
 * What a page held of a start of `source`, it holds of `source` too, but for
 * the text or the value that start ended in.
 *
 * @param source - The HTML.
 * @param lengths - How long the starts of it are that a page held before, the shortest first.
 * @param own - What of it is its own, each part where it is in the HTML.
 * @returns The texts, and whether a tag after them may be text.
 */
export function heldOf(source: string, lengths: readonly number[] = [], own = source): Held {
  const [texts, ends]: Made[][] = [[], []]
  const stops = [...lengths, source.length]
  let takesTags = false
  const madeOf = (from: number, end: number, kind: 'raw' | 'text' | 'value'): Made[] =>
    asHeld({ text: source.slice(from, end), own: own.slice(from, end) }, kind).filter(({ text }) =>
      hasLetter(text)
    )
  for (const { kind, from, written } of partsOf(source)) {
    const end = from + written.length
    if (kind === 'open') {
      takesTags ||= countUpTo(stops, end) > countUpTo(stops, from - 1)
    } else {
      texts.push(...madeOf(from, end, kind))
      for (const length of lengths.slice(countUpTo(lengths, from), countUpTo(lengths, end))) {
        const start = written.slice(0, length - from).lastIndexOf('\n') + 1
        ends.push(...madeOf(from + start, length, kind))
      }
    }
  }
  if (isHappyDOM()) {
    let from = 0
    for (const { index, 0: tag } of source.matchAll(HAPPY_DOM_TAG)) {
      texts.push(...madeOf(from, index, 'text'))
      from = index + tag.length
    }
    texts.push(...madeOf(from, source.length, 'text'))
  }
  return { texts, ends, takesTags }
}

/**
 * Whether the page is one of happy-dom, which tests run in.
 *
 * @returns Whether it is.
 */
function isHappyDOM(): boolean {
  return 'happyDOM' in globalThis
}

/**
 * The parts of HTML: each text as it is between two tags, what an element
 * holds in which a tag is text, and the value of each attribute that a reader
 * may be told.
 *
 * Where a tag is text, or starts an element, by where the page has it, as in
 * a drawing, what is after it is read as both, and so are the parts of that.
 *
 * @param source - The HTML.
 * @yields {Part} The parts, each once.
 */
function* partsOf(source: string): Generator<Part, void> {
  // Where the next text may start, each place once.
  let starts = [0]
  const startAt = (place: number): void => {
    if (!starts.includes(place)) {
      starts.push(place)
    }
  }
  // Where the text ends in which a tag is text, for the last one of each name.
  const ended = new Map<string, number>()
  // How many drawings are open, in which any element may hold others.
  let drawings = 0
  // Whether the last comment ends with the HTML, as each later one then does.
  let isLastComment = false
  while (starts.length > 0) {
    const from = Math.min(...starts)
    TAG.lastIndex = from
    const tag = TAG.exec(source)
    const at = tag?.index ?? source.length
    // No other start is before the tag, since each comes right after one.
    if (from < at) {
      yield { kind: 'text', from, written: source.slice(from, at) }
    }
    // Whatever the page took what is before the tag for, it reads on from there.
    starts = starts.filter(start => start > at)
    if (tag !== null) {
      const [found, slash, letter, comment] = tag
      let key = found
      let after = at + found.length
      let isClosed = false
      if (letter !== undefined) {
        const nameEnd = placeOf(source, after, NAME_END)
        key = source.slice(after - 1, nameEnd).toLowerCase()
        const end = yield* valuesIn(source, key, nameEnd)
        after = Math.min(end + 1, source.length)
        isClosed = source[end - 1] === '/'
        if (slash === '') {
          yield { kind: 'open', from: at + 2, written: source.slice(at + 2, end) }
        }
      } else if (comment === '!--') {
        after = isLastComment ? source.length : placeAfter(COMMENT_END, source, after)
        isLastComment = after === source.length
      } else if (comment !== undefined) {
        after = placeAfter(OTHER_END, source, after)
      }
      if (!isClosed && (key === 'svg' || key === 'math')) {
        drawings = Math.max(0, drawings + (slash === '' ? 1 : -1))
      }
      const ending = slash === '/' ? undefined : ENDS.get(key)
      // One that a slash closes in a drawing holds nothing another may hold.
      const place = isClosed ? `${key}/` : key
      if (ending !== undefined && (ended.get(place) ?? -1) < after) {
        ending.lastIndex = after
        const end = ending.exec(source)?.index ?? source.length
        ended.set(place, end)
        startAt(end)
        const kind = HOLDS_TAGS.get(key)
        if (kind !== undefined) {
          yield { kind, from: after, written: source.slice(after, end) }
          // What starts its end tag is text until that is whole.
          yield { kind: 'open', from: after, written: source.slice(after, end + 2 + key.length) }
        }
      }
      if (ending === undefined || isClosed || drawings > 0 || !HIDDEN.has(key)) {
        startAt(key === CDATA ? placeAfter(OTHER_END, source, after) : after)
      }
    }
  }
}

/**
 * The values of a tag that a reader may be told. An element of the page's own
 * may tell each that any other does, and so may one whose name is not known.
 *
 * Each sign that ends a part of the tag is looked for on its own, since a
 * value may be an image, and longer than what a pattern may match in Chromium.
 *
 * @param source - The HTML.
 * @param name - The name of the tag, in small letters.
 * @param from - Where that ends.
 * @yields {Part} The value of each attribute that may be one, as far as it is there.
 * @returns Where the sign is that ends the tag, which is no place in the HTML where none does.
 */
function* valuesIn(source: string, name: string, from: number): Generator<Part, number> {
  const values = new Map<string, Part>()
  let at = placeOf(source, from, GAP, false)
  while (at < source.length && source[at] !== '>') {
    // A name may start with any other sign. What the source does not spell
    // right before one may be another attribute.
    const nameEnd = placeOf(source, at + 1, ATTRIBUTE_END)
    const attribute = source.slice(at, nameEnd).toLowerCase().replace(/^\0/u, '')
    let start = placeOf(source, nameEnd, SPACES, false)
    let end = start
    at = end
    if (source[start] === '=') {
      start = placeOf(source, start + 1, SPACES, false)
      const quote = source[start]
      if (quote === '"' || quote === "'") {
        start++
        const found = source.indexOf(quote, start)
        end = found < 0 ? source.length : found
        at = end + 1
      } else {
        end = placeOf(source, start, VALUE_END)
        at = end
      }
    }
    // A page keeps the first of two that have one name.
    if (!values.has(attribute)) {
      values.set(attribute, { kind: 'value', from: start, written: source.slice(start, end) })
    }
    at = placeOf(source, at, GAP, false)
  }
  if (values.size > 0) {
    const read = (attribute: string): string | undefined => {
      const text = values.get(attribute)?.written
      return text && asHeld({ text, own: text }, 'value')[0].text
    }
    // A page makes an `<img>` of an `<image>`.
    const told = OWN_NAME.test(name)
      ? TOLD_ATTRIBUTES
      : toldOn(name === 'image' ? 'img' : name, read)
    for (const attribute of told) {
      const value = values.get(attribute)
      if (value !== undefined) {
        yield value
      }
    }
  }
  return at
}

/**
 * The first place in HTML where one of `signs` is.
 *
 * @param source - The HTML.
 * @param from - Where to look from.
 * @param signs - The signs.
 * @param isOne - Whether it is one of them that is looked for, and not any other.
 * @returns The place, or the end of the HTML where there is none.
 */
function placeOf(source: string, from: number, signs: string, isOne = true): number {
  let at = from
  while (at < source.length && signs.includes(source[at]) !== isOne) {
    at++
  }
  return at
}

/**
 * Where what comes after a part of HTML starts.
 *
 * @param end - What ends the part.
 * @param source - The HTML.
 * @param from - Where the part starts.
 * @returns The place, which is the end of the HTML where nothing ends the part.
 */
function placeAfter(end: RegExp, source: string, from: number): number {
  end.lastIndex = from
  return end.test(source) ? end.lastIndex : source.length
}

/**
 * A part of HTML as a page may hold it, which reads each reference to a
 * character as that.
 *
 * @param written - The part, as it is written.
 * @param kind - What it is.
 * @returns The part as it is held, in each way a page may read it.
 */
function asHeld(written: Made, kind: 'raw' | 'text' | 'value'): Made[] {
  if (kind === 'raw' || !written.text.includes('&')) {
    return [written]
  }
  const references = [...written.text.matchAll(REFERENCE)]
  const readAs = (way: keyof Read): Made => {
    let [text, own, from] = ['', '', 0]
    for (const { 0: reference, 1: hex, 2: decimal, index } of references) {
      const character =
        characterOf(hex === undefined ? Number(decimal) : Number.parseInt(hex, 16)) ??
        referenceOf(reference)[way]
      // One in a value is none of its own, but it may end a line there.
      const isOwn = written.own.startsWith(reference, index)
      text += written.text.slice(from, index) + character
      own += written.own.slice(from, index) + (isOwn ? character : blank(character))
      from = index + reference.length
    }
    return { text: text + written.text.slice(from), own: own + written.own.slice(from) }
  }
  const held = readAs('text')
  // Chromium reads a value as it does a text in some HTML, that of a few simple elements.
  const value = kind === 'value' ? readAs('value') : held
  return value.text === held.text ? [held] : [value, held]
}

/**
 * The character of a number, which a page reads as that: none of those it
 * takes for another, as it does that of a control which Windows had a letter
 * for.
 *
 * @param code - The number, or `NaN` for a reference that has none.
 * @returns The character, or `undefined` for any other number.
 */
function characterOf(code: number): string | undefined {
  return (code > 0 && code < 0x80) ||
    (code > 0x9f && code < 0xd800) ||
    (code > 0xdfff && code <= 0x10ffff)
    ? String.fromCodePoint(code)
    : undefined
}

/**
 * What a reference to a character is to a page, which is asked once.
 *
 * @param reference - The reference.
 * @returns What it is, in each place.
 */
function referenceOf(reference: string): Read {
  let read = referred.get(reference)
  if (read === undefined) {
    read = readReference(reference)
    if (referred.size === REMEMBERED) {
      referred.clear()
    }
    referred.set(reference, read)
  }
  return read
}

/**
 * What a reference to a character is to a page, which reads a name in HTML as
 * the longest one it knows.
 *
 * What a value of the application is read in must not fail the call that
 * gives it, so nothing is thrown by a page that takes only trusted HTML and
 * lets no policy be made. There only what is {@link NEEDED} is read.
 *
 * @param reference - The reference, with nothing in it that may start or end a tag.
 * @returns What it is, in each place.
 */
function readReference(reference: string): Read {
  const { document, trustedTypes } = globalThis as {
    readonly document?: Document
    readonly trustedTypes?: { createPolicy(name: string, rules: HTMLPolicy): HTMLPolicy }
  }
  if (document !== refused) {
    try {
      policy ??= trustedTypes?.createPolicy('intlify', { createHTML: html => html })
      // Where there is a comment, Chromium reads a value as any other page does.
      const html = `<i title="${reference}">${reference}</i><!---->`
      const holder = document!.createElement('div')
      holder.innerHTML = policy?.createHTML(html) ?? html
      const [{ textContent, title }] = holder.children as HTMLCollectionOf<HTMLElement>
      return { text: textContent, value: title }
    } catch {
      refused = document
    }
  }
  const text = reference.replace(NEEDED, (_, name: string) => NAMED[name.toLowerCase()])
  return { text, value: text }
}
