/**
 * @license MIT
 * @author kazuya kawaguchi (a.k.a. kazupon)
 */

/**
 * The check of the running page, which the dev server adds to each page it
 * serves.
 *
 * It reads the page when it starts, before the application's modules run,
 * and then what each change puts in it, and reports the text that did not
 * pass through Intlify: in the page's console, and to the dev server, which
 * logs it. It changes nothing on the page and stops nothing, and looks less
 * often at a page whose changes take it long to read. What the page's file
 * holds is reported at once, and any other text once it has been there for a
 * moment as it is, or as the page is left, so that an answer that is streamed
 * is reported when it stops, or once a report shows no more than its start,
 * and not at each word. A text is reported once until the page loads again,
 * whatever numbers are in it. Of texts in places that are alike, such as the
 * rows of a table, only the first ones are. Of a long text whose lines
 * passed, such as a log, only the lines added to them are read again. What
 * the project's author put off is not reported, where the page shows it as
 * the project's files spell it; a test that asks what the page shows is told
 * of it.
 *
 * It finds what is on the page while it runs, so a text is found once the
 * page has shown it. A text the application writes that is the same, letter
 * for letter, as one a message gave the page is not told apart from it, as
 * in the source locale, where a message gives what the source says; on a
 * page opened in another locale, it is.
 *
 * @module
 */

import { mayHoldTag } from './markup.ts'
import { isConnected, isElement, prototypeWith } from './nodes.ts'
import { delayed, paced } from './pace.ts'
import { besides, hasPassed, kept, recordOf } from './passed.ts'
import { inReports, isReport, keyOf, lineOf, PAGE_REPORT, said } from './report.ts'
import { DECIDING_ATTRIBUTES, shownIn, shownNow, TOLD_ATTRIBUTES, toldBy } from './shown.ts'
import { LONG } from './texts.ts'
import { kindOf, locator } from './unlocalized.ts'

import type { Besides } from './passed.ts'
import type { NamedText, PageReport } from './report.ts'
import type { Shown } from './shown.ts'

/** The connection to the dev server, as Vite gives it to a module. */
type Connection = { send(event: string, data: unknown): void }

/** What attaches a shadow root to the element it is called on. */
type AttachShadow = (this: Element, init: ShadowRootInit) => ShadowRoot

/** A text that did not pass through Intlify, which is not told yet. */
type Seen = {
  /** When it was read first, in milliseconds. */
  readonly since: number
  /** Where it was read since, each time. */
  readonly shown: Shown[]
}

/** What finds the texts to tell of those a page shows. */
type Finding = {
  /** Take in what was read at a time, in milliseconds. */
  see(shown: readonly Shown[], at: number): void
  /** The texts to tell of those read at `until` or before, each with where it is, which are given once. */
  settled(until: number): NamedText[]
  /** When the first of the others was read, or `undefined` where there is none. */
  next(): number | undefined
  /** Let go of the others. */
  clear(): void
}

/**
 * How long a text is on the page before it is told, in milliseconds: longer
 * than most parts of an answer that is streamed are apart, each of which makes
 * another text of it, and shorter than one who reads the console waits.
 */
const SETTLED = 250

/**
 * How many texts are reported of those in places that are alike, such as the
 * rows of a table: enough to see what fills them.
 */
const ALIKE = 20

/** The pages that are checked. */
const checked = new WeakSet<Document>()

/**
 * Check the page from now on, unless it is checked already, as one is that
 * a library changes into the next page to follow a link, whose scripts it
 * runs too.
 *
 * @param own - Whether the page's file is the project's. What another page holds when it starts {@link passPage | passed}.
 * @param deferred - The texts of what the project's author put off, which the dev server says the number of.
 * @param server - The connection to the dev server, which logs what is found; none where the server has none.
 * @returns What ends the check.
 */
export function checkPage(
  own: boolean,
  deferred: readonly string[] = [],
  server?: Connection
): () => void {
  if (checked.has(document)) {
    return () => {}
  }
  checked.add(document)
  recordOf()
  const texts = finding(besides(deferred))
  const report = (at: number): void => {
    for (const some of inReports(texts.settled(at - SETTLED))) {
      const found = { page: location.pathname, lang: document.documentElement.lang, texts: some }
      console.warn(`[intlify] ${said(found)}`)
      // Where the page shows its console, that is not the application's text.
      observer.takeRecords()
      server?.send(PAGE_REPORT, found satisfies PageReport)
    }
    const since = texts.next()
    if (since !== undefined) {
      lookLater(since + SETTLED - at)
    }
  }
  // As the page made them, since one may make thousands before they are read.
  let changes: MutationRecord[][] = []
  const read = (at: number): void => {
    const unread = changes.flat()
    changes = []
    texts.see(changed(unread, observe), at)
    report(at)
  }
  const look = paced(read)
  const lookLater = delayed(look)
  // Nothing that is there goes on once the page is left.
  const leave = (): void => read(Infinity)
  const observer = new MutationObserver(made => {
    changes.push(made)
    look()
  })
  const observe = (root: Node): void => {
    observer.observe(root, {
      attributeFilter: [...TOLD_ATTRIBUTES, ...DECIDING_ATTRIBUTES],
      characterData: true,
      childList: true,
      subtree: true
    })
  }
  observe(document)
  addEventListener('pagehide', leave)
  if (own) {
    // No code of the application ran yet that could go on with one of them.
    texts.see(shownIn(document, observe), -Infinity)
    report(-Infinity)
  } else {
    passPage(observe)
  }
  // No change of the page tells of a root attached to an element it holds,
  // such as the one a custom element gets once the application defines it.
  const restore = onAttached(observe)
  return () => {
    restore()
    removeEventListener('pagehide', leave)
    observer.disconnect()
    changes = []
    texts.clear()
    checked.delete(document)
  }
}

/**
 * Take each text the page holds now for one that passed, since the page is
 * another program's, such as the one a test runner opens, whose title is not
 * the application's.
 *
 * @param onRoot - Called with each open shadow root of the page.
 */
export function passPage(onRoot?: (root: ShadowRoot) => void): void {
  recordOf()
  for (const { text } of shownIn(document, onRoot)) {
    kept(text, true)
  }
}

/**
 * What finds, of the texts a page shows, those that did not pass through
 * Intlify, each once it has been there for long enough.
 *
 * @param deferred - The texts that are not told of either.
 * @returns What finds them.
 */
function finding(deferred: Besides): Finding {
  // What the texts told are known by, and the lines that tell them, which a
  // page that shows its console shows.
  const told = new Set<string>()
  // Those that are not told yet by what they are known by, the oldest first.
  const seen = new Map<string, Seen>()
  // How many texts were told in the places of each kind, and the kinds of
  // which no more is.
  const counts = new Map<string, number>()
  const full = new Set<string>()
  const isOther = passing(deferred)
  return {
    see(shown, at) {
      for (const one of shown) {
        const key = keyOf(one.text)
        const known = seen.get(key)
        if (known !== undefined) {
          known.shown.push(one)
        } else if (!told.has(key) && !(full.size > 0 && full.has(kindOf(one))) && isOther(one)) {
          seen.set(key, { since: at, shown: [one] })
        }
      }
    },
    settled(until) {
      const locate = locator()
      const found: NamedText[] = []
      for (const [key, { since, shown }] of seen) {
        if (since > until) {
          break
        }
        seen.delete(key)
        // It may be drawn again since, or have gone from one place of several.
        const one = firstOf(
          shown,
          now => keyOf(now.text) === key && !full.has(kindOf(now)) && isOther(now)
        )
        if (one !== undefined) {
          const kind = kindOf(one)
          const count = (counts.get(kind) ?? 0) + 1
          counts.set(kind, count)
          const named = count < ALIKE ? locate(one) : { ...locate(one), isLast: true }
          if (count === ALIKE) {
            full.add(kind)
          }
          told.add(key).add(keyOf(lineOf(named)))
          found.push(named)
        }
      }
      return found
    },
    next: () => seen.values().next().value?.since,
    clear: () => seen.clear()
  }
}

/**
 * The first of some texts that the page still shows.
 *
 * @param shown - The texts, as they were when they were read.
 * @param isIt - Whether one, as the page holds it now, is what is looked for.
 * @returns The text as it is now, or `undefined` where none is there.
 */
function firstOf(shown: readonly Shown[], isIt: (now: Shown) => boolean): Shown | undefined {
  for (const one of shown) {
    const now = shownNow(one)
    if (now !== undefined && isIt(now)) {
      return now
    }
  }
  return undefined
}

/**
 * What tells whether a text did not pass through Intlify, reading only what
 * is new of a long one: a log that is added to all the time would take as
 * long as all of it each time. A short one is read whole, which takes less
 * than to look for it in the long one its element held.
 *
 * @param deferred - The texts that count as if they had.
 * @returns The function that tells it.
 */
function passing(deferred: Besides): (shown: Shown) => boolean {
  // Of the long text each element held last, the lines that had passed.
  const lines = new WeakMap<Element, string>()
  return shown => {
    const { text, element } = shown
    const isLong = text.length >= LONG
    const read = isLong ? addedTo(lines.get(element) ?? '', text) : text
    if (!hasPassed(read, undefined, mayHoldTag(shown), deferred)) {
      return !isReport(text)
    }
    if (isLong) {
      // The last one may go on.
      lines.set(element, text.slice(0, text.lastIndexOf('\n') + 1))
    }
    return false
  }
}

/**
 * The lines a text adds to those before it, as a log does that shows its
 * newest ones last or first, and may show its oldest ones no more.
 *
 * @param before - The lines before, each with its end.
 * @param text - The text.
 * @returns The lines it adds; all of them when it holds the others in another way.
 */
function addedTo(before: string, text: string): string {
  const now = text.endsWith('\n') ? text : `${text}\n`
  // The one or the other starts with a line of the other's. Two parts of texts
  // of this length are compared many times as fast as `startsWith()` does it.
  const kept = before.slice(placeOf(now, before))
  if (now.slice(0, kept.length) === kept) {
    return now.slice(kept.length)
  }
  const from = placeOf(before, now)
  const old = now.slice(from, from + before.length)
  return before.slice(0, old.length) === old
    ? now.slice(0, from) + now.slice(from + old.length)
    : now
}

/**
 * Where the first line of some is in others.
 *
 * @param some - The lines, each with its end.
 * @param others - The others.
 * @returns The place, the start of the others when it is not in them.
 */
function placeOf(some: string, others: string): number {
  const line = some.slice(0, some.indexOf('\n') + 1)
  return others.startsWith(line) ? 0 : others.indexOf(`\n${line}`) + 1
}

/**
 * Tell of each open shadow root of the page from now on, as it is attached.
 *
 * @param onRoot - Called with the root, which holds nothing yet.
 * @returns What ends it.
 */
function onAttached(onRoot: (root: ShadowRoot) => void): () => void {
  const page = prototypeWith('attachShadow') as { attachShadow: AttachShadow }
  const before = page.attachShadow
  let isTold = true
  const attach: AttachShadow = function (...given) {
    const root = Reflect.apply(before, this, given)
    // One in another document, as a parser makes, is on no page.
    if (isTold && root.mode === 'open' && root.ownerDocument === document) {
      onRoot(root)
    }
    return root
  }
  page.attachShadow = attach
  return () => {
    isTold = false
    // Unless something else took its place, which may call it.
    if (page.attachShadow === attach) {
      page.attachShadow = before
    }
  }
}

/**
 * The texts that changes put in the page, of the nodes that are still there.
 * Each is read once, as the page holds it now, however often it changed.
 *
 * @param changes - The changes.
 * @param onRoot - Called with each open shadow root in what they added.
 * @returns The texts.
 */
function changed(changes: readonly MutationRecord[], onRoot: (root: ShadowRoot) => void): Shown[] {
  const nodes = new Set<Node>()
  const attributes = new Map<Element, Set<string>>()
  for (const { type, target, addedNodes, attributeName } of changes) {
    if (type === 'childList') {
      addedNodes.forEach(node => nodes.add(node))
    } else if (attributeName === null || DECIDING_ATTRIBUTES.includes(attributeName)) {
      // An attribute that decides what is read may have hidden all in it.
      nodes.add(target)
    } else if (isElement(target)) {
      const names = attributes.get(target) ?? new Set()
      attributes.set(target, names.add(attributeName))
    }
  }
  const done = new Set<Node>()
  const held = [...nodes].filter(isConnected).flatMap(node => shownIn(node, onRoot, done))
  const told = [...attributes]
    .filter(([element]) => isConnected(element) && !done.has(element))
    .flatMap(([element, names]) => [...names].flatMap(name => toldBy(element, name) ?? []))
  return [...told, ...held]
}
