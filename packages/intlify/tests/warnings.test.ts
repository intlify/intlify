import { describe, expect, test } from 'vite-plus/test'

import { beside, newIn, without } from '../src/warnings.ts'

import type { WarnedPlace, WarningKind } from '../src/native.ts'
import type { Warnings } from '../src/warnings.ts'

/**
 * A kind of warning.
 *
 * @param reason - Its code.
 * @param places - Each place it is at.
 * @returns The kind.
 */
function kind(reason: string, ...places: WarnedPlace[]): WarningKind {
  return { reason, meaning: `It is ${reason}.`, fix: 'Fix it.', places }
}

/**
 * A place of a warning.
 *
 * @param path - Its file.
 * @param line - Its line.
 * @param text - The text there.
 * @returns The place.
 */
function at(path: string, line: number, text: string): WarnedPlace {
  return { path, line, column: 15, text, subject: `${path}  '${text}'` }
}

describe('newIn', () => {
  /**
   * What a reader told of `before` is told of `now`.
   *
   * @param before - The warnings of the project the reader was told of.
   * @param now - Those of it now.
   * @returns The new ones.
   */
  function fresh(before: WarningKind[], now: WarningKind[]): readonly WarningKind[] {
    const told = newIn({ project: before, outside: [] }, new Map()).now
    const { project, outside } = newIn({ project: now, outside: [] }, told).fresh
    expect(outside).toEqual([])
    return project
  }

  test('a reader told of nothing is told of each', () => {
    const kinds = [
      kind('markup', at('a.ts', 3, 'Read')),
      kind('page-text', at('index.html', 1, 'Inbox'))
    ]
    expect(fresh([], kinds)).toEqual(kinds)
  })

  test('what the reader was told of is no news, wherever its line is now', () => {
    const before = [kind('markup', at('a.ts', 3, 'Read'))]
    expect(fresh(before, [kind('markup', at('a.ts', 9, 'Read'))])).toEqual([])
  })

  test('only what is new of a kind is told', () => {
    const before = [kind('markup', at('a.ts', 3, 'Read'))]
    const others = [at('a.ts', 4, 'And'), at('b.ts', 3, 'Read')]
    const now = [kind('markup', at('a.ts', 3, 'Read'), ...others)]
    expect(fresh(before, now)).toEqual([kind('markup', ...others)])
  })

  test('the same text of another kind is new', () => {
    const before = [kind('markup', at('a.ts', 3, 'Read'))]
    const other = kind('page-text', at('a.ts', 3, 'Read'))
    expect(fresh(before, [...before, other])).toEqual([other])
  })

  test('a sentence that says something else of the same place is new', () => {
    const said = (reason: string): WarningKind => ({ reason, places: [at('a.ts', 3, 'Read')] })
    const other = said('its ja translation groups digits')
    expect(fresh([said('its ja translation pads them')], [other])).toEqual([other])
  })

  test.each(['meaning', 'fix'])('another %s of the same code at the same place is new', part => {
    const before = kind('fallback-unused', at('web.json', 4, '"ja"'))
    const other = { ...before, [part]: 'It is something else.' }
    expect(fresh([before], [other])).toEqual([other])
  })

  test('one more of the same text is told with each place of it, as either may be the new one', () => {
    const before = [kind('markup', at('a.ts', 3, 'Read'))]
    const now = [kind('markup', at('a.ts', 3, 'Read'), at('a.ts', 8, 'Read'))]
    expect(fresh(before, now)).toEqual(now)
  })

  test('one less of the same text is no news', () => {
    const before = [kind('markup', at('a.ts', 3, 'Read'), at('a.ts', 8, 'Read'))]
    expect(fresh(before, [kind('markup', at('a.ts', 8, 'Read'))])).toEqual([])
  })

  test('what was gone and is back is new again', () => {
    const warnings: Warnings = { project: [kind('markup', at('a.ts', 3, 'Read'))], outside: [] }
    const told = newIn(warnings, new Map()).now
    const gone = newIn({ project: [], outside: [] }, told)
    expect(gone.fresh).toEqual({ project: [], outside: [] })
    expect(newIn(warnings, gone.now).fresh).toEqual(warnings)
  })

  test('what only the build tool finds is told apart from what the project holds', () => {
    const page = kind('page-text', at('index.html', 1, 'Inbox'))
    const about = kind('page-text', at('about.html', 1, 'About'))
    const { fresh: first, now } = newIn({ project: [page], outside: [] }, new Map())
    expect(first).toEqual({ project: [page], outside: [] })
    expect(newIn({ project: [page], outside: [about] }, now).fresh).toEqual({
      project: [],
      outside: [about]
    })
  })

  test('what only the build tool finds is no news once the reader was told of it', () => {
    const warnings: Warnings = { project: [], outside: [kind('unread', at('lib/a.ts', 1, ''))] }
    const { now } = newIn(warnings, new Map())
    expect(newIn(warnings, now).fresh).toEqual({ project: [], outside: [] })
  })

  test('the places the reader was told of are not counted as news', () => {
    const page = (...lines: number[]): Warnings => ({
      project: [],
      outside: [kind('page-text', ...lines.map(line => at('about.html', line, 'Read')))]
    })
    const first = newIn(page(1, 2, 3), new Map())
    expect(first.places).toBe(3)
    // One more of the same text, told with the others, as either may be the new one.
    const more = newIn(page(1, 2, 3, 4), first.now)
    expect(more.fresh).toEqual(page(1, 2, 3, 4))
    expect(more.places).toBe(1)
    // The reader was not told of the last two either.
    const told = without(first.now, page(2, 3).outside)
    expect(newIn(page(1, 2, 3), told).places).toBe(2)
    expect(newIn(page(1, 2, 3, 4), told).places).toBe(3)
    expect(newIn(page(1, 2, 3), first.now).places).toBe(0)
  })
})

describe('beside', () => {
  test('all there is in the files of some warnings is beside them', () => {
    const some = [kind('markup', at('a.ts', 3, 'Read')), kind('page-text', at('b.html', 1, 'And'))]
    const others = [at('a.ts', 9, 'Send'), at('c.ts', 1, 'Read')]
    const all = [
      kind('markup', at('a.ts', 3, 'Read'), ...others),
      kind('page-text', at('b.html', 1, 'And')),
      kind('unread', at('c.ts', 0, ''))
    ]
    expect(beside(some, all)).toEqual([
      kind('markup', at('a.ts', 3, 'Read'), at('a.ts', 9, 'Send')),
      kind('page-text', at('b.html', 1, 'And'))
    ])
    expect(beside([], all)).toEqual([])
  })
})

describe('without', () => {
  /** A page that says the same on five lines, and something else on one. */
  const lines = [1, 2, 3, 4, 5].map(line => at('about.html', line, 'Read'))
  const other = at('about.html', 9, 'And')

  /**
   * What a reader is told of `now`, who was told of the page but for `unsaid`.
   *
   * @param unsaid - The places the text left out.
   * @param now - The places now.
   * @returns The places to tell of.
   */
  function rest(unsaid: WarnedPlace[], now: WarnedPlace[]): readonly WarnedPlace[] {
    const page = (places: WarnedPlace[]): Warnings => ({
      project: [],
      outside: places.length === 0 ? [] : [kind('page-text', ...places)]
    })
    const first = newIn(page([...lines, other]), new Map())
    const told = without(first.now, page(unsaid).outside)
    return newIn(page(now), told).fresh.outside.flatMap(({ places }) => places)
  }

  test('what a text left out is told of, and nothing else', () => {
    expect(rest([other], [...lines, other])).toEqual([other])
    expect(rest(lines.slice(2), [...lines, other])).toEqual(lines.slice(2))
  })

  test('it is told of wherever it is once the others are settled', () => {
    const moved = at('about.html', 4, 'And')
    expect(rest([lines[4], other], [lines[3], lines[4], moved])).toEqual([lines[4], moved])
    // One of the same text was settled, and maybe the one that was not told of.
    expect(rest(lines.slice(1), lines.slice(0, 2))).toEqual(lines.slice(0, 2))
  })

  test('one more of the same text is told with each place of it', () => {
    const now = [at('about.html', 7, 'Read'), ...lines]
    expect(rest(lines.slice(4), now)).toEqual(now)
  })

  test('what a text left out and is gone is not told of', () => {
    expect(rest([other], lines)).toEqual([])
  })

  test('it is the last of its file, in whichever order the places are given', () => {
    // As those a translation is said of, which are in the order of IDs.
    const given = [lines[3], lines[0], lines[4], lines[2], lines[1]]
    expect(rest(lines.slice(3), given)).toEqual([lines[3], lines[4]])
  })

  test('no more is left than there is', () => {
    expect(rest(lines, lines.slice(3))).toEqual(lines.slice(3))
  })
})
