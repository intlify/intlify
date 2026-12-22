import { describe, expect, test } from 'vite-plus/test'

import { inReports, isReport, keyOf, said } from '../src/report.ts'

import type { PageReport, UnlocalizedText } from '../src/report.ts'

/** How a text is settled, which every report says. */
const FIX =
  'fix: Write UI text with `intent()`; pass a value that stays as written through `noIntent(value, reason)` where it is shown, and mark an element another library fills with `translate="no"`.'

/**
 * A page's report of one text.
 *
 * @param text - The text.
 * @returns The report.
 */
function reportOf(text: string): PageReport {
  return { page: '/', lang: 'ja', texts: [{ text, element: 'p', attribute: null }] }
}

describe('keyOf', () => {
  test('a text is known by what it says besides its numbers, of any script', () => {
    expect(keyOf('Saved 3 of 10')).toBe('Saved 0 of 0')
    expect(keyOf('Saved ٣٤ of 7')).toBe(keyOf('Saved 3 of 10'))
    expect(keyOf('Saved')).toBe('Saved')
  })

  test('a number, a time and a date are one number each, however they are written', () => {
    const numbers = ['3', '10:30', '10:30:15', '2026-12-26', '1,234,567.89', '1 234 567']
    const keys = numbers.map(number => keyOf(`Saved ${number} ago`))
    expect(new Set(keys)).toEqual(new Set(['Saved 0 ago']))
  })

  test('the white space of a text is no part of what it is known by', () => {
    expect(keyOf('\n  Saved\n\t 3   items ')).toBe('Saved 0 items')
  })

  test('one longer than a line is known by its start and its end', () => {
    const name = 'Harbor Coffee Roasters and Boat Rental Limited'
    expect(keyOf(name)).toBe('Harbor Coffee Roasters and …ental Limited')
    expect(keyOf(`${name} is closed today`)).toBe('Harbor Coffee Roasters and … closed today')
    expect(keyOf('𠮷'.repeat(41))).toBe(`${'𠮷'.repeat(27)}…${'𠮷'.repeat(13)}`)
  })

  test('one as long as a log is known by its start alone, which no short one is', () => {
    const start = 'The harbor opens at nine, closes at six.'
    const longest = start.padEnd(320, ' and so on')
    expect(keyOf(longest)).toBe(`${longest.slice(0, 27)}…${longest.slice(-13)}`)
    expect(keyOf(`${longest}.`)).toBe(`${start}…`)
    expect(keyOf(longest.repeat(20))).toBe(`${start}…`)
    expect(keyOf(`Saved${' '.repeat(1000)}by Ada`)).toBe('Saved…')
    expect(keyOf(`Saved ${'1'.repeat(1000)} by Ada`)).toBe('Saved 0…')
    expect(keyOf(`${' '.repeat(1000)}Saved`)).toBe('Saved')
  })
})

describe('isReport', () => {
  test('what a report says is one, wherever it is in a text', () => {
    expect(isReport(said(reportOf('Saved')))).toBe(true)
    expect(isReport(`Ready\n${said(reportOf('Saved'))}\nDone`)).toBe(true)
    expect(isReport('The card did not pass through the reader')).toBe(false)
  })

  test('each line that every report says is one by itself', () => {
    const [first, fix] = said(reportOf('Saved')).split('\n')
    expect(isReport(first)).toBe(true)
    expect(isReport(fix)).toBe(true)
  })
})

describe('inReports', () => {
  /**
   * Texts of 40 characters each.
   *
   * @param count - How many.
   * @returns The texts.
   */
  function texts(count: number): UnlocalizedText[] {
    return Array.from({ length: count }, (_, index) => ({
      text: 'a'.repeat(40),
      element: `main > p:nth-of-type(${index + 1})`,
      attribute: null
    }))
  }

  test('no text takes no report', () => {
    expect(inReports([])).toEqual([])
  })

  test('a few texts take one', () => {
    expect(inReports(texts(50))).toEqual([texts(50)])
  })

  test('more take as many as it takes to say each whole, in order', () => {
    const reports = inReports(texts(1000))
    expect(reports.flat()).toEqual(texts(1000))
    const lengths = reports.map(report => said({ page: '/', lang: 'ja', texts: report }).length)
    // A message of 10,000 is logged whole, and one of 8,000 is not split.
    expect(Math.max(...lengths)).toBeLessThan(10_000)
    expect(Math.min(...lengths.slice(0, -1))).toBeGreaterThan(8000)
  })

  test('a text whose place is longer than a report is said in one of its own', () => {
    const [first, last] = texts(2)
    const deep = { ...first, element: 'div > '.repeat(2000) }
    expect(inReports([first, deep, last])).toEqual([[first], [deep], [last]])
  })
})

describe('said', () => {
  test('a report says how many texts there are, how to settle one, and where each is', () => {
    expect(
      said({
        page: '/inbox',
        lang: 'ja',
        texts: [
          { text: 'Saved', element: 'main > p#status', attribute: null },
          { text: 'Close', element: 'main > button', attribute: 'title' }
        ]
      })
    ).toBe(
      `2 text(s) on /inbox in ja did not pass through Intlify, so they show as written in every locale
  ${FIX}
    main > p#status  'Saved'
    main > button  (title)  'Close'`
    )
  })

  test('the last text named of those in places like its own says so', () => {
    const texts = [
      { text: 'Ada', element: 'tr:nth-of-type(1) > td', attribute: null },
      { text: 'Bea', element: 'tr:nth-of-type(2) > td', attribute: 'title', isLast: true }
    ]
    expect(said({ page: '/', lang: 'ja', texts }).split('\n').slice(2)).toEqual([
      "    tr:nth-of-type(1) > td  'Ada'",
      "    tr:nth-of-type(2) > td  (title)  'Bea'  (others in places like this are not named)"
    ])
  })

  test('a page that says no language is named without one', () => {
    expect(said({ ...reportOf('Saved'), lang: '' })).toBe(
      `1 text(s) on / did not pass through Intlify, so they show as written in every locale\n  ${FIX}\n    p  'Saved'`
    )
  })

  /**
   * What the last line of a report shows of a text.
   *
   * @param text - The text.
   * @returns What it shows.
   */
  function shownOf(text: string): string {
    return said(reportOf(text)).split('\n').at(-1)!.slice("    p  '".length, -1)
  }

  test('a text longer than a line is shown by its start and its end, cut between characters', () => {
    expect(shownOf('𠮷'.repeat(40))).toBe('𠮷'.repeat(40))
    expect(shownOf(`${'𠮷'.repeat(28)}${'野'.repeat(13)}`)).toBe(
      `${'𠮷'.repeat(27)}…${'野'.repeat(13)}`
    )
    expect(shownOf('Harbor Coffee Roasters and Boat Rental Limited is closed today')).toBe(
      'Harbor Coffee Roasters and … closed today'
    )
  })

  test('one as long as a log is shown by its start alone', () => {
    expect(shownOf(`${'𠮷'.repeat(80)}${'野'.repeat(160)}`)).toBe(
      `${'𠮷'.repeat(27)}…${'野'.repeat(13)}`
    )
    expect(shownOf(`${'𠮷'.repeat(80)}${'野'.repeat(161)}`)).toBe(`${'𠮷'.repeat(40)}…`)
  })

  test('no control character of what a page says reaches the log', () => {
    expect(
      said({
        page: '/a\nb',
        lang: 'j\u001b[2Ja',
        texts: [
          { text: 'Sa\u0007v\u0007ed', element: 'p#a\r', attribute: 'ti\ttle' },
          { text: `\u0007${'a'.repeat(40)}`, element: 'p', attribute: null }
        ]
      })
    ).toBe(
      `2 text(s) on /a b in j [2Ja did not pass through Intlify, so they show as written in every locale\n  ${FIX}\n    p#a   (ti tle)  'Sa v ed'\n    p  ' ${'a'.repeat(26)}…${'a'.repeat(13)}'`
    )
  })
})
