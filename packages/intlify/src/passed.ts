/**
 * @license MIT
 * @author kazuya kawaguchi (a.k.a. kazupon)
 */

/**
 * What passed through Intlify on a page of the dev server.
 *
 * The modules of a development build record each text they give the
 * application: what a message formats to, each part of one assembled into
 * nodes, and each value `noIntent()` keeps as written. The check of the
 * running page compares what the page shows with this record. A text is
 * given as it is, so a development build shows what a production build
 * does; a production build records nothing and holds none of this.
 *
 * The page has one record, whichever copy of this module asks for it. It
 * holds the texts of each locale apart, so that a text left from another
 * locale after the page changed its own can be told.
 *
 * @module
 */

import { holdsTag, withTag } from './markup.ts'
import { add, holdMessage, holds, isMadeOf, noTexts, ownOf, readMarkup } from './texts.ts'

import type { Texts } from './texts.ts'
import type { LocaleModule } from 'virtual:intlify/locales'

/** What passed on a page. */
type Passed = {
  /** The texts the messages gave, by the locale they are in. */
  readonly given: Map<string, Texts>
  /** The texts `noIntent()` keeps as written: for good, those the source holds. */
  readonly written: Texts
  /** The lines the page showed that are made of several texts, of whichever locale. */
  readonly made: Texts
}

/**
 * Texts that count besides those that passed for the one who asks with them,
 * and for no other, such as those of what the project's author put off.
 */
export type Besides = {
  /** The texts, for good. */
  readonly texts: Texts
  /** The lines the page showed that are made of several texts, of these or of those that passed. */
  readonly made: Texts
}

/** Where the page's record is, for every copy of this module. */
const RECORD = Symbol.for('intlify.passed')

/**
 * Whether the page has a record: a module of a development build has given
 * the application a text, or the running page is checked.
 *
 * @returns Whether it has.
 */
export function isRecording(): boolean {
  return RECORD in globalThis
}

/**
 * The page's record, made the first time.
 *
 * @returns The record.
 */
export function recordOf(): Passed {
  const page = globalThis as { [RECORD]?: Passed }
  return (page[RECORD] ??= { given: new Map(), written: noTexts(), made: noTexts() })
}

/**
 * The locales some message of which has given the page a text.
 *
 * @returns The locales, in the order they first did.
 */
export function givenLocales(): string[] {
  return [...recordOf().given.keys()]
}

/**
 * Texts to {@link hasPassed | ask with}, as the source spells them, each with
 * a U+0000 for what it does not, such as a value.
 *
 * @param texts - The texts.
 * @returns What to ask with.
 */
export function besides(texts: readonly string[]): Besides {
  const held = { texts: noTexts(), made: noTexts() }
  for (const text of texts.flatMap(text => [text, ...withTag(text)])) {
    add(held.texts, text, true)
  }
  return held
}

/**
 * Record a value the application keeps as written on purpose, as
 * `noIntent()` does.
 *
 * @param value - The value.
 * @param isLiteral - Whether the source holds the value itself, so that there is only a fixed number of them.
 * @returns The same value.
 */
export function kept<T>(value: T, isLiteral = false): T {
  add(recordOf().written, copyOf(typeof value === 'string' ? value : shownAs(value)), isLiteral)
  return value
}

/**
 * A text to hold in place of one the page gives, which may be cut from a
 * longer one, as the last line of a log is: in Safari, such a one holds all of
 * that for as long as it is held.
 *
 * @param text - The text.
 * @returns The same text, cut from no more than a copy of it. One that a template makes is no copy yet, and what is cut from that is `text` again.
 */
function copyOf(text: string): string {
  return [text, '\n'].join('').slice(0, -1)
}

/**
 * What a page shows of a value that is no string, which the platform writes
 * as one: the HTML of a `TrustedHTML`, or what an error says.
 *
 * It is written as one once more than in a production build, which only a
 * value whose `toString()` gives another text each time can tell. TypeScript
 * takes none that is no string.
 *
 * @param value - The value.
 * @returns The text, empty for a value the platform cannot write.
 */
function shownAs(value: unknown): string {
  try {
    return String(value)
  } catch {
    return ''
  }
}

/**
 * A locale's module that records what it gives: the text each message
 * formats to, and each text part and option of one assembled into nodes.
 *
 * @param module - The locale's generated module.
 * @returns A module that gives the same.
 */
export function recorded(module: LocaleModule): LocaleModule {
  const textsGiven = (): Texts => {
    const { given } = recordOf()
    const texts = given.get(module.locale) ?? noTexts()
    given.set(module.locale, texts)
    return texts
  }
  const give = (handle: number, text: string, own: string): void =>
    add(textsGiven(), text, module.parameters[handle].length === 0, own)
  return {
    ...module,
    messages: module.messages.map((write, handle) =>
      write === null
        ? null
        : (slots, context) => {
            const text = write(slots, context)
            const own = ownOf(textsGiven(), text, slots)
            give(handle, text, own)
            holdMessage(textsGiven(), text, own)
            return text
          }
    ),
    parts: module.parts?.map((write, handle) =>
      write === null
        ? null
        : (slots, context) => {
            const parts = write(slots, context)
            for (const part of parts) {
              if (typeof part === 'string') {
                give(handle, part, ownOf(textsGiven(), part, slots))
                continue
              }
              // The options of a markup are the name and the value of each.
              for (const [index, option] of part[2]?.entries() ?? []) {
                if (index % 2 === 1 && typeof option === 'string') {
                  // One that the message was given is that alone, with no marks.
                  give(handle, option, slots.includes(option) ? '' : option)
                }
              }
            }
            return parts
          }
    )
  }
}

/**
 * Whether a text the page holds is made of texts that passed, with nothing
 * else in it but what holds no letter, such as spaces and digits.
 *
 * With a locale, a value the application keeps does not count when a message
 * of another gave the same: a function that shows a text its callers have
 * localized passes it on so. It does when the source holds the value, or when
 * each message that gave it only showed what it was given.
 *
 * A text with a tag in it counts too where a tag of the page's own may be
 * text, once HTML that passed {@link Texts.takesTags | stopped in one}: that
 * may have taken it in. HTML that only counts besides has not, as the source
 * spells all of it.
 *
 * Of the texts that count besides, a letter alone that has a case only ends a
 * word: with some of them, most words in capitals would be made of them.
 *
 * @param text - The text.
 * @param locale - The locale whose texts count, besides those that stay as written; the texts of every locale without it.
 * @param mayHoldTag - Whether a tag in HTML may be text where the page holds the text.
 * @param beside - The texts that count besides, if any.
 * @returns Whether it is.
 */
export function hasPassed(
  text: string,
  locale?: string,
  mayHoldTag = false,
  beside?: Besides
): boolean {
  const { given, written } = recordOf()
  const { made } = beside ?? recordOf()
  const all = [...given.values()]
  const asked = locale === undefined ? all : [given.get(locale) ?? noTexts()]
  if (locale !== undefined) {
    // What another locale gave is told from what is kept in HTML too.
    all.forEach(readMarkup)
  }
  // Asked of a line that none of those holds.
  const isLeft = (line: number): boolean =>
    !written.lasting.has(line) && all.some(texts => holds(texts, line))
  const passed = [written, ...asked]
  return (
    isMadeOf(
      text,
      beside === undefined ? passed : [...passed, beside.texts],
      (line, isInWord) =>
        asked.some(texts => holds(texts, line) || holds(texts, -line)) ||
        (beside !== undefined && !isInWord && holds(beside.texts, line)) ||
        (holds(written, line) && !isLeft(line)),
      locale === undefined ? made : undefined
    ) ||
    (mayHoldTag && holdsTag(text) && passed.some(({ takesTags }) => takesTags))
  )
}
