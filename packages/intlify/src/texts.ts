/**
 * @license MIT
 * @author kazuya kawaguchi (a.k.a. kazupon)
 */

/**
 * The texts that passed through Intlify, and whether a text of the page is
 * made of them.
 *
 * A text is known by its lines, which `innerText` puts in a text node each,
 * and a line by a number made from its characters, so that the texts of a
 * page left open take no more of it than a word each. Only those given last
 * are held whole, to tell them where another text shows them. So a long one
 * that grows, such as a log or an answer that is given again at each part of
 * it, is added from where it was before, and not from its start each time.
 *
 * @module
 */

import { blank, heldOf, mayBeMarkup } from './markup.ts'
import { hasLetter } from './shown.ts'
import { countUpTo } from './sorted.ts'

import type { Made } from './markup.ts'

/** A long text, held whole. */
type Long = Made & {
  /**
   * For one that is not of a fixed number, the {@link Texts.recent | lines
   * given last} when it was given. As long as these are the ones, no line of
   * it is forgotten.
   */
  readonly lines?: Set<number>
}

/** A text that may be HTML and waits to be read as it. */
type Unread = {
  /** Whether it is one of a fixed number. */
  lasts: boolean
  /** What of it is its own, any time it was given. */
  own: string
  /** How long each text was that it grew from while it waits, the shortest first. */
  readonly lengths: number[]
  /** How much there is to read of it at most, in UTF-16 code units. */
  units: number
}

/**
 * The texts one locale's messages gave, or those `noIntent()` keeps.
 *
 * Each line is held by its {@link numberOf | number}: less than zero, that of
 * one that has only the values the text was made with, such as a name, and so
 * is no text of its own.
 */
export type Texts = {
  /** The lines of those that are of a fixed number. */
  readonly lasting: Set<number>
  /** The lines of the others that were given last. */
  recent: Set<number>
  /** The lines of the others that were given before {@link Texts.recent | these}. */
  before: Set<number>
  /**
   * How long the lines that start with each UTF-16 code unit are, the
   * shortest first, to try only what may match where a line is made of
   * several texts.
   */
  readonly lengths: Map<string, number[]>
  /** The long texts given last, the last one at the end. */
  readonly long: Long[]
  /**
   * The others that a message was last, the last one at the end, each with
   * what of it is {@link Made.own | its own}, if that has a letter.
   */
  readonly short: Map<string, string>
  /**
   * The texts that may be HTML. They are read as it once a text of the page
   * is no other text, since most are shown as they are.
   */
  readonly unread: Map<string, Unread>
  /**
   * Whether one that was read as HTML stopped where a tag the page writes
   * next may be text, as in the value of an attribute.
   */
  takesTags: boolean
}

/**
 * How many lines with a value in them are known at least, the ones given
 * last: a page left open shows new ones for as long as it runs.
 */
export const RECENT = 1 << 17

/**
 * How long a text is, in UTF-16 code units, to be held whole, so that only
 * what is new of it is looked at as it grows.
 */
export const LONG = 1000

/** How many long texts are held whole. */
const HELD = 8

/** How many of the others are. */
const HELD_SHORT = 1 << 12

/** How many texts that may be HTML wait to be read as it, and how much there is to read of them. */
const WAITING = { texts: 1000, units: 1 << 20 }

/**
 * How many places a line the page holds is split at, at most, to tell
 * whether it is made of texts that passed. It takes thousands of texts in
 * one line to need as many.
 */
const TRIES = 1 << 16

/** What the two numbers of a line are multiplied by at each code unit. */
const FACTORS = [0x9e3779b1, 0x85ebca77] as const

/**
 * The characters that keep a value's direction apart from the text's around
 * it. No reader sees one, so a text the code took them out of is the same.
 */
const ISOLATES = /[\u2066-\u2069]/gu

/** Those a message opens the place of a value with, by its direction, and the one that closes it. */
const OPENING = ['\u2066', '\u2067', '\u2068']
const CLOSING = '\u2069'

/** What a message says by itself has one of these: a letter, or a digit, as a date has that it writes. */
const SAID = /[\p{Alphabetic}\p{N}]/u

/** What ends a line, and what stands where a text goes on with what is not known of it, such as a value. */
const BREAK = /\r\n|[\r\n\0]/u

/** A letter of a case, with another letter right after it. */
const IN_A_WORD = /^\p{Cased}\p{Alphabetic}/u

/**
 * No texts yet.
 *
 * @returns A record of its own.
 */
export function noTexts(): Texts {
  return {
    lasting: new Set(),
    recent: new Set(),
    before: new Set(),
    lengths: new Map(),
    long: [],
    short: new Map(),
    unread: new Map(),
    takesTags: false
  }
}

/**
 * Add a text to `texts`.
 *
 * @param texts - The texts.
 * @param text - The text.
 * @param lasts - Whether it is one of a fixed number, which is known for good.
 * @param own - What of it is {@link Made.own | its own}, which is all of it for one made with no value, or empty for one that is all of a value.
 */
export function add(texts: Texts, text: string, lasts: boolean, own = text): void {
  const lines = lasts ? undefined : texts.recent
  const from = text.length < LONG ? undefined : hold(texts.long, { text, own, lines })
  const grown = from !== undefined && from.lines === lines ? from.text : ''
  // The last line of what it grew from may go on.
  const start = grown.lastIndexOf('\n') + 1
  addLines(texts, { text: text.slice(start), own: own.slice(start) }, lasts)
  if (mayBeMarkup(text)) {
    wait(texts, text, { lasts, own, grown })
  }
}

/**
 * Hold the whole text of a message, besides {@link add | adding} it: the code
 * may give it to another one as a value, as it does no part of a text in a
 * markup, no option, and no text that is no message's.
 *
 * @param texts - What the messages of its locale gave.
 * @param text - The text.
 * @param own - What of it is {@link Made.own | its own}. With no letter, as a number has none, the same may be of anything, and it is not held.
 */
export function holdMessage(texts: Texts, text: string, own: string): void {
  // A long one is held already.
  if (text.length < LONG && hasLetter(own)) {
    holdShort(texts.short, text, own)
  }
}

/**
 * What of a text a message wrote is {@link Made.own | its own}: all of it, but
 * for the values it shows as they are given. It shows each between two marks,
 * and so tells it from one of its own that reads the same.
 *
 * @param texts - What the messages of its locale gave. Where a value is one of these, what was that one's own is so here too.
 * @param text - The text.
 * @param values - What the message was given.
 * @returns The text with spaces for what is not its own, each line where it was.
 */
export function ownOf(texts: Texts, text: string, values: readonly unknown[]): string {
  // The longest first, since one may show another.
  const shown = values
    .filter(value => typeof value === 'string' || typeof value === 'number')
    .map(String)
    .sort((one, other) => other.length - one.length)
  return shown.reduce((all, value) => {
    const placed = value + CLOSING
    const own = ownIn(texts, value) + CLOSING
    return all.replaceAll(placed, (_, at: number) => (OPENING.includes(all[at - 1]) ? own : placed))
  }, text)
}

/**
 * What of a value is a message's own: what was so of the text, where the value
 * is one of those that a message was last, and nothing of any other value.
 *
 * @param texts - What the messages gave.
 * @param value - The value.
 * @returns The value with spaces for what is no message's own.
 */
function ownIn({ long, short }: Texts, value: string): string {
  // One that others show again and again is held for as long as they do.
  if (value.length >= LONG) {
    const one = long.find(({ text, own }) => text === value && hasLetter(own))
    if (one !== undefined) {
      hold(long, one)
    }
    return one?.own ?? blank(value)
  }
  const own = short.get(value)
  if (own !== undefined) {
    holdShort(short, value, own)
  }
  return own ?? blank(value)
}

/**
 * Whether a text the page holds is made of `among`, with nothing else in it
 * but what holds no letter, such as spaces and digits. One that takes too
 * many {@link TRIES | tries} to tell is taken for one that is.
 *
 * @param text - The text.
 * @param among - The texts it may be made of.
 * @param counts - Whether a line one of them holds counts, by its number, and whether it is a letter that another comes right after, as in a word.
 * @param made - The lines known to be made of several, to which this adds those it finds, so that each is read so once.
 * @returns Whether it is.
 */
export function isMadeOf(
  text: string,
  among: readonly Texts[],
  counts: (line: number, isInWord: boolean) => boolean,
  made: Texts = noTexts()
): boolean {
  const isMade = (): boolean => text.split(BREAK).every(line => isLine(line, among, counts, made))
  return (
    isMade() ||
    // Else it may be from a text that was set as HTML.
    (among.map(readMarkup).includes(true) && isMade())
  )
}

/**
 * Hold a text that is no long one whole, in place of the one given longest ago
 * once there are too many.
 *
 * @param held - The texts held, the last one at the end.
 * @param text - The text.
 * @param own - What of it is its own.
 */
function holdShort(held: Map<string, string>, text: string, own: string): void {
  held.delete(text)
  held.set(text, own)
  if (held.size > HELD_SHORT) {
    const [oldest] = held.keys()
    held.delete(oldest)
  }
}

/**
 * Hold a long text whole, in place of one it grew from.
 *
 * @param held - The texts held, the last one at the end.
 * @param one - The text.
 * @returns The longest text held that it starts with, if any.
 */
function hold(held: Long[], one: Long): Long | undefined {
  let from: Long | undefined
  for (const before of held) {
    const { length } = before.text
    // Many times as fast as `startsWith()` for a text of this length.
    if (
      length > (from?.text.length ?? 0) &&
      one.text.slice(0, length) === before.text &&
      one.own.slice(0, length) === before.own
    ) {
      from = before
    }
  }
  if (from !== undefined) {
    held.splice(held.indexOf(from), 1)
  }
  held.push(one)
  if (held.length > HELD) {
    held.shift()
  }
  return from
}

/**
 * Have a text that may be HTML wait to be read as it, in place of one it
 * grew from, all of which but what that ended in is in it too.
 *
 * @param texts - The texts.
 * @param text - The text.
 * @param how - Whether it is of a fixed number, what of it is its own, and the text it grew from, or an empty one.
 */
function wait(
  texts: Texts,
  text: string,
  { lasts, own, grown }: Pick<Unread, 'lasts' | 'own'> & { readonly grown: string }
): void {
  const { unread } = texts
  const from = unread.get(grown)
  let one = unread.get(text)
  const isSame = from !== undefined && own.slice(0, grown.length) === from.own
  if (one === undefined && isSame && !from.lasts) {
    unread.delete(grown)
    from.lengths.push(grown.length)
    // At most the last line of what it was is read again.
    from.units += text.length - (grown.lastIndexOf('\n') + 1)
    from.own = own
    one = from
  }
  one ??= { lasts, own, lengths: [], units: text.length }
  one.lasts ||= lasts
  if (one.own === '') {
    one.own = own
  } else if (own !== '' && own !== one.own) {
    one.own = one.own.replace(/ /gu, (_, at: number) => own[at])
  }
  unread.set(text, one)
  let [count, units] = [0, 0]
  for (const waiting of unread.values()) {
    count += 1 + waiting.lengths.length
    units += waiting.units
  }
  if (count > WAITING.texts || units > WAITING.units) {
    readMarkup(texts)
  }
}

/**
 * Add each text of those that wait to be read as HTML.
 *
 * @param texts - The texts.
 * @returns Whether any waited.
 */
export function readMarkup(texts: Texts): boolean {
  const unread = [...texts.unread]
  texts.unread.clear()
  for (const [source, { lasts, own, lengths }] of unread) {
    const held = heldOf(source, lengths, own)
    held.texts.forEach(made => addLines(texts, made, lasts))
    held.ends.forEach(made => addLines(texts, made, false))
    texts.takesTags ||= held.takesTags
  }
  return unread.length > 0
}

/**
 * Add each line of a text that holds a letter.
 *
 * @param texts - The texts.
 * @param made - The text, and what of it is its own.
 * @param lasts - Whether it is known for good.
 */
function addLines(texts: Texts, { text, own }: Made, lasts: boolean): void {
  // Most texts are made with no value.
  const owned = own === text ? undefined : own.split(BREAK)
  for (const [index, one] of text.split(BREAK).entries()) {
    const line = compared(one)
    if (hasLetter(line)) {
      const lengths = texts.lengths.get(line[0]) ?? []
      const count = countUpTo(lengths, line.length)
      if (lengths[count - 1] !== line.length) {
        lengths.splice(count, 0, line.length)
        texts.lengths.set(line[0], lengths)
      }
      const number = numberOf(line)
      const isOwn = owned === undefined || SAID.test(owned[index]?.trim() ?? '')
      addNumber(texts, isOwn ? number : -number, lasts)
    }
  }
}

/**
 * Add the number of a line, and forget those of the lines given longest ago
 * once there are too many.
 *
 * @param texts - The texts.
 * @param number - The number.
 * @param lasts - Whether it is known for good.
 */
function addNumber(texts: Texts, number: number, lasts: boolean): void {
  if (lasts) {
    texts.lasting.add(number)
    return
  }
  texts.recent.add(number)
  if (texts.recent.size === RECENT) {
    texts.before = texts.recent
    texts.recent = new Set()
  }
}

/**
 * Whether one of `texts` holds a line.
 *
 * @param texts - The texts.
 * @param line - The line's number, less than zero to ask for a value they were made with.
 * @returns Whether one does.
 */
export function holds({ lasting, recent, before }: Texts, line: number): boolean {
  return lasting.has(line) || recent.has(line) || before.has(line)
}

/**
 * Whether a line is made of the texts of `among`.
 *
 * @param one - The line.
 * @param among - The texts.
 * @param counts - Whether a line one of them holds counts, by its number, and whether it is a letter that another comes right after.
 * @param made - The lines known to be made of several, to which this adds the line if it is.
 * @returns Whether it is.
 */
function isLine(
  one: string,
  among: readonly Texts[],
  counts: (line: number, isInWord: boolean) => boolean,
  made: Texts
): boolean {
  const line = compared(one)
  if (!hasLetter(line)) {
    return true
  }
  // Most lines are one text, or a line of one, which is read once.
  const number = numberOf(line)
  if (counts(number, false) || holds(made, number)) {
    return true
  }
  const numberIn = numbersIn(line)
  let tries = 0
  // Where what passes from `at` on may end.
  const endsFrom = function* (at: number): Generator<number, void> {
    for (const texts of among) {
      const lengths = texts.lengths.get(line[at]) ?? []
      // The longest first, so that a text after a name is tried whole.
      for (let index = countUpTo(lengths, line.length - at) - 1; index >= 0; index--) {
        tries++
        const end = at + lengths[index]
        const isInWord = end === at + 1 && IN_A_WORD.test(line.slice(at, end + 1))
        if (counts(numberIn(at, end), isInWord)) {
          yield end
        }
      }
    }
    // The other half of a character that holds no letter holds none either.
    if (!hasLetter(String.fromCodePoint(line.codePointAt(at) ?? 0))) {
      yield at + 1
    }
  }
  // Each way on from the start, the one tried last at the end.
  const ways = [endsFrom(0)]
  const reached = new Set([0])
  for (let way = ways.at(-1); way !== undefined; way = ways.at(-1)) {
    const { done, value: end } = way.next()
    if (end === line.length || tries >= TRIES) {
      addNumber(made, number, false)
      return true
    }
    if (done === true) {
      ways.pop()
    } else if (!reached.has(end)) {
      reached.add(end)
      ways.push(endsFrom(end))
    }
  }
  return false
}

/**
 * A text as it is compared with another: without what no reader sees, which
 * is the space around it and the {@link ISOLATES | isolates} in it.
 *
 * @param line - The text, such as a line.
 * @returns The text to compare.
 */
function compared(line: string): string {
  return line.replace(ISOLATES, '').trim()
}

/**
 * The number a line is known by, made of two hashes of its UTF-16 code
 * units, 53 bits together, which no two lines of a page have in common but
 * by a chance too small to meet.
 *
 * @param line - The line.
 * @returns The number.
 */
function numberOf(line: string): number {
  let one = 0
  let other = 0
  for (let at = 0; at < line.length; at++) {
    const unit = line.charCodeAt(at) + 1
    one = (Math.imul(one, FACTORS[0]) + unit) | 0
    other = (Math.imul(other, FACTORS[1]) + unit) | 0
  }
  return together(one, other)
}

/**
 * The {@link numberOf | number} of every part of a line, each told from two
 * places of the line without reading the part, once the line is read.
 *
 * @param line - The line.
 * @returns A function that gives the number of what is between two places.
 */
function numbersIn(line: string): (start: number, end: number) => number {
  const [one, other] = FACTORS.map(factor => {
    // The hash of what is before each place, and the factor to the power of
    // each length.
    const before = new Int32Array(line.length + 1)
    const power = new Int32Array(line.length + 1)
    power[0] = 1
    for (let at = 0; at < line.length; at++) {
      before[at + 1] = Math.imul(before[at], factor) + line.charCodeAt(at) + 1
      power[at + 1] = Math.imul(power[at], factor)
    }
    return (start: number, end: number): number =>
      before[end] - Math.imul(before[start], power[end - start])
  })
  return (start, end) => together(one(start, end), other(start, end))
}

/**
 * Two hashes of 32 bits as one number: all bits of one, and the higher ones
 * of the other, which depend on more of the line, as many as a number holds.
 *
 * @param one - The first hash.
 * @param other - The second.
 * @returns The number, an integer a double holds exactly.
 */
function together(one: number, other: number): number {
  return (one >>> 0) * 2 ** 21 + (other >>> 11)
}
