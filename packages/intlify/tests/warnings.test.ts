import { describe, expect, test } from 'vite-plus/test'

import { countOf, merged, newIn, stopped, warned } from '../src/warnings.ts'

import type { WarningKind } from '../src/native.ts'

/**
 * A kind of warning.
 *
 * @param said - What it says.
 * @param places - Each place it is at, such as `a.ts:1:2 'Save'`.
 * @returns The kind.
 */
function kind(said: string, ...places: string[]): WarningKind {
  return {
    said,
    places: places.map(shown => ({ shown, subject: shown.replace(/:\d+:\d+/, '') }))
  }
}

const PAGE_TEXT = 'page-text: It is not read.\nfix: Mark it.'
const MARKUP = 'markup-not-assembled: It is text.\nfix: Assemble it.'

describe('countOf', () => {
  test('each place of each kind counts', () => {
    expect(countOf([])).toBe(0)
    expect(countOf([kind(PAGE_TEXT, 'a:1:1', 'a:1:1'), kind(MARKUP, 'b:1:1')])).toBe(3)
  })
})

describe('merged', () => {
  test('a kind in several lists is one, with the places of each', () => {
    const project = [kind(PAGE_TEXT, 'index.html:1:8'), kind(MARKUP, 'src/app.ts:3:15')]
    const outside = [
      kind('module-unread: Unread.', 'lib/a.ts:1:1'),
      kind(PAGE_TEXT, 'about.html:4:9')
    ]
    expect(merged(project, outside)).toEqual([
      kind(PAGE_TEXT, 'index.html:1:8', 'about.html:4:9'),
      kind(MARKUP, 'src/app.ts:3:15'),
      kind('module-unread: Unread.', 'lib/a.ts:1:1')
    ])
  })

  test('lists without a warning have none together', () => {
    expect(merged([], [])).toEqual([])
  })
})

describe('warned', () => {
  test('says how many there are, then each kind with its places', () => {
    const kinds = [
      kind(MARKUP, "src/app.ts:3:15  'Read'", "src/app.ts:9:15  'And'"),
      kind(PAGE_TEXT, "index.html:1:8  'Inbox'")
    ]
    expect(warned(kinds)).toBe(
      [
        '3 warning(s):',
        '  markup-not-assembled: It is text.',
        '  fix: Assemble it.',
        "    src/app.ts:3:15  'Read'",
        "    src/app.ts:9:15  'And'",
        '  page-text: It is not read.',
        '  fix: Mark it.',
        "    index.html:1:8  'Inbox'"
      ].join('\n')
    )
  })
})

describe('stopped', () => {
  test('says how to build anyway, and names each warning itself', () => {
    expect(stopped([kind(PAGE_TEXT, "index.html:1:8  'Inbox'")])).toBe(
      [
        '1 warning(s) stop a production build: fix each where it is, or pass `stopOnWarnings: false` to intlify() to build anyway',
        '  page-text: It is not read.',
        '  fix: Mark it.',
        "    index.html:1:8  'Inbox'"
      ].join('\n')
    )
  })
})

describe('newIn', () => {
  /**
   * What a reader told of `before` is told of `now`.
   *
   * @param before - The warnings the reader was told of.
   * @param now - The warnings now.
   * @returns The new ones.
   */
  function fresh(before: WarningKind[], now: WarningKind[]): WarningKind[] {
    return newIn(now, newIn(before, new Map()).now).fresh
  }

  test('a reader told of nothing is told of each', () => {
    const kinds = [kind(MARKUP, "a.ts:3:15 'Read'"), kind(PAGE_TEXT, "index.html:1:8 'Inbox'")]
    expect(fresh([], kinds)).toEqual(kinds)
  })

  test('what the reader was told of is no news, wherever its line is now', () => {
    expect(fresh([kind(MARKUP, "a.ts:3:15 'Read'")], [kind(MARKUP, "a.ts:9:2 'Read'")])).toEqual([])
  })

  test('only what is new of a kind is told', () => {
    const before = [kind(MARKUP, "a.ts:3:15 'Read'")]
    const now = [kind(MARKUP, "a.ts:3:15 'Read'", "a.ts:4:15 'And'", "b.ts:3:15 'Read'")]
    expect(fresh(before, now)).toEqual([kind(MARKUP, "a.ts:4:15 'And'", "b.ts:3:15 'Read'")])
  })

  test('the same text of another kind is new', () => {
    const now = [kind(MARKUP, "a.ts:3:15 'Read'"), kind(PAGE_TEXT, "a.ts:3:15 'Read'")]
    expect(fresh([kind(MARKUP, "a.ts:3:15 'Read'")], now)).toEqual([
      kind(PAGE_TEXT, "a.ts:3:15 'Read'")
    ])
  })

  test('one more of the same text is told with each place of it, as either may be the new one', () => {
    const before = [kind(MARKUP, "a.ts:3:15 'Read'")]
    const now = [kind(MARKUP, "a.ts:3:15 'Read'", "a.ts:8:15 'Read'")]
    expect(fresh(before, now)).toEqual(now)
  })

  test('one less of the same text is no news', () => {
    const before = [kind(MARKUP, "a.ts:3:15 'Read'", "a.ts:8:15 'Read'")]
    expect(fresh(before, [kind(MARKUP, "a.ts:8:15 'Read'")])).toEqual([])
  })

  test('what was gone and is back is new again', () => {
    const kinds = [kind(MARKUP, "a.ts:3:15 'Read'")]
    const told = newIn(kinds, new Map()).now
    const gone = newIn([], told)
    expect(gone.fresh).toEqual([])
    expect(newIn(kinds, gone.now).fresh).toEqual(kinds)
  })
})
