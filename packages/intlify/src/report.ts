/**
 * @license MIT
 * @author kazuya kawaguchi (a.k.a. kazupon)
 */

/**
 * What a page of the dev server reports of the text it shows that did not
 * pass through Intlify, as its console and the server's log say it.
 *
 * @module
 */

/**
 * A text the page shows that did not pass through Intlify.
 */
export interface UnlocalizedText {
  /** The text, its white space collapsed. */
  readonly text: string
  /**
   * Where the element that holds it is, as a selector that finds it, such as
   * `p#status` or `body > main > p`. What comes after a `#shadow-root` is in
   * the shadow root of the element before it.
   */
  readonly element: string
  /** The attribute that holds it, such as `title`, or `null` for the element's own text. */
  readonly attribute: string | null
}

/**
 * A text a report names.
 */
export type NamedText = UnlocalizedText & {
  /** Whether it is the last one named of those in places like its own, such as the other rows of a table. */
  readonly isLast?: boolean
}

/** What a page tells the dev server. */
export type PageReport = {
  /** The page's path. */
  readonly page: string
  /** The language the page says it is in, empty when it says none. */
  readonly lang: string
  /** The texts. */
  readonly texts: readonly NamedText[]
}

/** The event a page sends a {@link PageReport} to the dev server by. */
export const PAGE_REPORT = 'intlify:unlocalized'

/**
 * Whether what came by {@link PAGE_REPORT} is a report. Any script of a page
 * can send one, a page that is still open may be checked by another version of
 * this package, and Vite ends the dev server when what listens throws.
 *
 * @param given - What came.
 * @returns Whether it is.
 */
export function isPageReport(given: unknown): given is PageReport {
  const { page, lang, texts } = membersOf(given)
  return (
    typeof page === 'string' &&
    typeof lang === 'string' &&
    Array.isArray(texts) &&
    texts
      .map(membersOf)
      .every(
        ({ text, element, attribute }) =>
          typeof text === 'string' &&
          typeof element === 'string' &&
          (attribute === null || typeof attribute === 'string')
      )
  )
}

/**
 * The members of a value.
 *
 * @param given - The value, of any kind.
 * @returns Its members, none for one that can have none.
 */
function membersOf(given: unknown): Readonly<Record<string, unknown>> {
  return (given ?? {}) as Record<string, unknown>
}

/**
 * How much one report says of its texts, in UTF-16 code units. Vite cuts a
 * message of a page's console at 10,000 where it logs one, so more is said
 * in more messages.
 */
const MOST = 8000

/** The longest text a report's line shows whole, in characters. */
const LONGEST = 40

/**
 * How many of these are the end of a longer one, which tells it from the
 * others that start as it does, such as a name from what code writes after it.
 */
const END = 13

/**
 * The longest text whose end is shown and known, in UTF-16 code units. One
 * that is longer may be a log, whose end is another one all the time.
 */
const LONG = 8 * LONGEST

/** What a report says of all its texts, and how to settle one. */
const OUTCOME = 'did not pass through Intlify, so they show as written in every locale'
const FIX =
  'fix: Write UI text with `intent()`; pass a value that stays as written through `noIntent(value, reason)` where it is shown, and mark an element another library fills with `translate="no"`.'

/** A number, a time, or a date, with what is between its digits. */
const NUMBER = /\p{N}+(?:[\p{P} ]\p{N}+)*/gu

/**
 * What a text is known by, so that one is said once: what a report shows of
 * it, whatever numbers are in it, such as a time or a count.
 *
 * @param text - The text.
 * @returns What it is known by.
 */
export function keyOf(text: string): string {
  const all = text.trim()
  const known = collapsed(all.slice(0, LONG)).replace(NUMBER, '0')
  return all.length > LONG ? `${known.slice(0, LONGEST)}…` : cut(known)
}

/**
 * Whether a text holds what every report says, as an element that shows the
 * page's console does.
 *
 * @param text - The text.
 * @returns Whether it does.
 */
export function isReport(text: string): boolean {
  return text.includes(OUTCOME) || text.includes(FIX)
}

/**
 * Texts in as many reports as it takes for each to be logged whole.
 *
 * @param texts - The texts.
 * @returns The texts of each report.
 */
export function inReports(texts: readonly NamedText[]): NamedText[][] {
  const reports: NamedText[][] = []
  let length = MOST
  for (const text of texts) {
    const line = lineOf(text).length
    if (length + line > MOST) {
      reports.push([])
      length = 0
    }
    reports.at(-1)?.push(text)
    length += line
  }
  return reports
}

/**
 * What a report says: how many texts there are, how to settle one, and
 * where each is, as the project's warnings are said.
 *
 * @param report - What the page reported.
 * @returns The text, without a prefix.
 */
export function said({ page, lang, texts }: PageReport): string {
  const language = lang === '' ? '' : ` in ${plain(lang)}`
  return `${texts.length} text(s) on ${plain(page)}${language} ${OUTCOME}\n  ${FIX}${texts.map(lineOf).join('')}`
}

/**
 * What a report says of one text: where it is, the text or what it starts and
 * ends with, and whether no other is named in places like that.
 *
 * @param text - The text.
 * @returns The line, with the line break before it.
 */
export function lineOf({ text, element, attribute, isLast = false }: NamedText): string {
  const about = attribute === null ? '' : `  (${plain(attribute)})`
  const others = isLast ? '  (others in places like this are not named)' : ''
  return `\n    ${plain(element)}${about}  '${plain(cut(text))}'${others}`
}

/**
 * A text as a page shows it, whose white space reads as one space.
 *
 * @param text - The text.
 * @returns The text, its white space collapsed.
 */
export function collapsed(text: string): string {
  return text.trim().replace(/\s+/gu, ' ')
}

/**
 * A text as a report's line shows it.
 *
 * @param text - The text.
 * @returns The text, or what it starts with and what it ends with, `…` in place of the rest.
 */
function cut(text: string): string {
  if (text.length > LONG) {
    // A character takes two code units at most.
    return `${Array.from(text.slice(0, 2 * LONGEST))
      .slice(0, LONGEST)
      .join('')}…`
  }
  const characters = Array.from(text)
  return characters.length > LONGEST
    ? `${characters.slice(0, LONGEST - END).join('')}…${characters.slice(-END).join('')}`
    : text
}

/**
 * A text as one line of a log holds it, which no control character in it
 * can change.
 *
 * @param text - The text.
 * @returns The text, each control character a space.
 */
function plain(text: string): string {
  return text.replace(/\p{Cc}/gu, ' ')
}
