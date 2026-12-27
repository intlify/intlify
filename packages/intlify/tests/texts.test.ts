import { beforeEach, describe, expect, test, vi } from 'vite-plus/test'

import { add, holds, isMadeOf, noTexts, readMarkup, RECENT } from '../src/texts.ts'

import type { Texts } from '../src/texts.ts'

// What a page holds of a text that is set as HTML is told by the tests in
// `markup.test.ts`, and by those in `dom` for what only a browser reads.

let texts = noTexts()

beforeEach(() => {
  texts = noTexts()
})

/**
 * Give the page a text with a value in it.
 *
 * @param text - The text.
 */
function give(text: string): void {
  add(texts, text, false)
}

/**
 * Whether a text the page shows is made of those it was given.
 *
 * @param text - The text.
 * @param among - Those that count.
 * @returns Whether it is.
 */
function passes(text: string, among: readonly Texts[] = [texts]): boolean {
  return isMadeOf(text, among, line => among.some(one => holds(one, line)))
}

/**
 * Those of `shown` that are not made of the texts the page was given, which
 * a test expects to be none.
 *
 * @param shown - The texts the page shows.
 * @returns The texts.
 */
function missed(shown: readonly string[]): string[] {
  return shown.filter(text => !passes(text))
}

/**
 * How many UTF-16 code units are split into lines while `run` runs, which is
 * how much of the texts is looked at.
 *
 * @param run - What to run.
 * @returns The count.
 */
function lookedAt(run: () => void): number {
  const split = vi.spyOn(String.prototype, 'split')
  try {
    run()
    return split.mock.contexts.reduce<number>((sum, text) => sum + String(text).length, 0)
  } finally {
    split.mockRestore()
  }
}

describe('one line', () => {
  test('a text no one gave is not made of those given', () => {
    give('Save')
    const shown = ['Cancel', 'S', 'Saved', 'save', 'Save it', 'It: Save']
    expect(missed(shown)).toEqual(shown)
  })

  test('what holds no letter may be around a text and between two', () => {
    give('Save')
    give('Cancel')
    const shown = ['Save', ' Save ', '1. Save (2)', 'Save / Cancel', 'SaveCancel', '✓ Save']
    expect(missed(shown)).toEqual([])
    expect(passes('Save or Cancel')).toBe(false)
  })

  test('a text without a letter needs none', () => {
    expect(missed(['', ' ', '12:30', '×', '😀'])).toEqual([])
  })

  test('a text without a letter is none to be made of', () => {
    give('12')
    give('')
    expect(texts).toEqual(noTexts())
  })

  test('every way to split a text is tried', () => {
    for (const text of ['ab', 'a', 'bcd', 'abc']) {
      give(text)
    }
    // `abc` and `ab` start it too, and lead nowhere.
    expect(passes('abcd')).toBe(true)
    expect(passes('abcda')).toBe(true)
    expect(passes('abcdb')).toBe(false)
  })

  test('a text is made of those of several, each split where its own end', () => {
    const names = noTexts()
    give('Save')
    add(names, 'Ada', false)
    add(names, 'Saver', false)
    expect(passes('Save Ada', [texts, names])).toBe(true)
    expect(passes('Ada: Saver, Save', [texts, names])).toBe(true)
    expect(passes('Save Ada', [texts])).toBe(false)
    expect(passes('Save Ada', [names])).toBe(false)
  })

  test('a line that does not count is none to be made of', () => {
    give('Save')
    give('Ada')
    const [save, ada] = texts.recent
    expect(isMadeOf('Save Ada', [texts], line => line === save || line === ada)).toBe(true)
    expect(isMadeOf('Save Ada', [texts], line => line === save)).toBe(false)
    expect(isMadeOf('Ada', [texts], line => line === save)).toBe(false)
    expect(isMadeOf('Save', [texts], line => line === save)).toBe(true)
  })

  test('one that is a value the text was made with is held as that, by the number less than zero', () => {
    add(texts, 'Saved by \u2068Ada\u2069', false, ['Ada'])
    add(texts, '\u2068Ada\u2069', false, ['Ada'])
    const [saved, ada] = texts.recent
    expect([saved > 0, ada < 0]).toEqual([true, true])
    expect(passes('Saved by Ada')).toBe(true)
    expect(passes('Ada')).toBe(false)
    expect(isMadeOf('Ada', [texts], line => holds(texts, -line))).toBe(true)
  })

  test('one that is a value with isolates and spaces of its own is held as that too', () => {
    const value = ' Saved by \u2068Ada\u2069 '
    add(texts, `\u2068${value}\u2069`, false, [value])
    expect(passes('Saved by Ada')).toBe(false)
    expect(isMadeOf('Saved by Ada', [texts], line => holds(texts, -line))).toBe(true)
  })

  test('one that is a text of its own too is held as both', () => {
    add(texts, '\u2068Ada\u2069', false, ['Ada'])
    give('Ada')
    expect(texts.recent.size).toBe(2)
    expect(passes('Ada')).toBe(true)
  })

  test('one made of several is not split again once it was found', () => {
    give('Save')
    give('Ada')
    const made = noTexts()
    const counts = vi.fn<(line: number) => boolean>(line => holds(texts, line))
    const asked = (text: string): number => {
      counts.mockClear()
      isMadeOf(text, [texts], counts, made)
      return counts.mock.calls.length
    }
    expect(asked('Save Ada')).toBeGreaterThan(1)
    expect(asked('Save Ada')).toBe(1)
    // One that is one text is held already, and one that is made of none is told each time.
    asked('Save')
    asked('Save Bea')
    expect(made.recent.size).toBe(1)
    expect(asked('Save Bea')).toBeGreaterThan(1)
  })

  test('a letter of two code units is one letter', () => {
    give('𠮷野家')
    expect(missed(['𠮷野家', '😀𠮷野家😀'])).toEqual([])
    expect(passes('𠮷')).toBe(false)
    expect(passes('𠮷野家𠮷')).toBe(false)
  })

  test('a text the code took the isolates or the space around it from is the same', () => {
    give('Saved by \u2068Ada\u2069 ')
    give('\u2066Bea\u2069')
    expect(missed(['Saved by \u2068Ada\u2069 ', 'Saved by Ada', 'Bea', '\u2067Bea\u2069'])).toEqual(
      []
    )
    expect(missed(['Saved by \u2068Ada\u2069: Bea', '\u2068Saved by Ada\u2069 (Bea)'])).toEqual([])
    expect(passes('Ada')).toBe(false)
  })

  test('a text is told as one that tries every way to split it tells it', () => {
    // Every start of the text from which given texts and what holds no letter lead to its end.
    const reaches = (text: string, given: ReadonlySet<string>): boolean => {
      const ends = [true]
      for (let at = 1; at <= text.length; at++) {
        ends[at] = ends.some(
          (reached, from) =>
            reached &&
            from < at &&
            (given.has(text.slice(from, at)) || (at === from + 1 && /[ .]/u.test(text[from])))
        )
      }
      return ends[text.length]
    }
    let seed = 20261223
    const random = (below: number): number => (seed = (seed * 48271) % 2147483647) % below
    const word = (letters: string, most: number): string =>
      Array.from({ length: 1 + random(most) }, () => letters[random(letters.length)]).join('')
    const counts = { passed: 0, not: 0 }
    for (let round = 0; round < 300; round++) {
      texts = noTexts()
      const given = new Set(Array.from({ length: 1 + random(5) }, () => word('ab', 3)))
      given.forEach(give)
      for (let index = 0; index < 20; index++) {
        const text = word('ab .', 8).trim()
        const expected = reaches(text, given)
        counts[expected ? 'passed' : 'not']++
        expect(passes(text), `${JSON.stringify(text)} of ${[...given].join(', ')}`).toBe(expected)
      }
    }
    expect(Math.min(counts.passed, counts.not)).toBeGreaterThan(500)
  })

  test('what follows a place is tried once, however many ways lead to it', () => {
    for (const text of ['x', 'xa', 'aa', 'aaaa', 'ay']) {
      give(text)
    }
    // `xa` starts it too, and leads to every second place in millions of ways, and to its end in none.
    expect(passes(`x${'a'.repeat(81)}y`)).toBe(true)
    expect(passes(`x${'a'.repeat(82)}z`)).toBe(false)
  })

  test('a text that takes too many tries to tell is not said to be another', () => {
    give('a')
    for (let length = 1; length <= 2000; length++) {
      give(`a${'b'.repeat(length)}`)
    }
    // At each `a`, each of these that is no longer than the rest is tried before it alone is.
    expect(passes(`${'a'.repeat(300)}c`)).toBe(false)
    expect(passes(`${'a'.repeat(3000)}c`)).toBe(true)
  })

  test('a text longer than what is left of a line is not tried', () => {
    give('Save')
    for (let length = 100; length < 40_000; length++) {
      texts.lengths.get('S')!.push(length)
    }
    expect(passes('Save. Save. Saved')).toBe(false)
  })

  // Found by trying texts until two had one of the two hashes in common.
  test.each([
    { hash: 'first', text: 'ynqgzkfv', other: 'ukytwnkc' },
    { hash: 'second', text: 'suofkzgv', other: 'lmbkyzzm' }
  ])('two texts that have the $hash hash in common are told apart', ({ text, other }) => {
    give(text)
    expect(passes(text)).toBe(true)
    expect(passes(other)).toBe(false)
  })
})

describe('a text that may be HTML', () => {
  test('it waits to be read as it, and no other does', () => {
    for (const text of ['Fish & chips', '<b>Acme</b> Mail', '5 < 6 for all', 'Fish &amp; chips']) {
      give(text)
    }
    expect([...texts.unread.keys()]).toEqual([
      '<b>Acme</b> Mail',
      '5 < 6 for all',
      'Fish &amp; chips'
    ])
  })

  test('those that wait are read once there is much to read of all of them', () => {
    const much = 'Acme '.repeat(1 << 16)
    for (const start of ['<b>', '<i>', '<p>']) {
      give(start + much)
    }
    expect(texts.unread.size).toBe(3)
    give(`<u>${much}`)
    expect(texts.unread.size).toBe(0)
  })

  describe('that stops in a tag', () => {
    beforeEach(() => {
      give('<a title="Open')
    })

    test('it may take in a tag, as is known once it is read', () => {
      expect(texts.takesTags).toBe(false)
      readMarkup(texts)
      expect(texts.takesTags).toBe(true)
    })

    test('it may beside one that is whole', () => {
      give('<b>Ada</b>')
      readMarkup(texts)
      expect(texts.takesTags).toBe(true)
    })

    test('a text with a tag in it is not made of it', () => {
      expect(passes('Open the<b class=')).toBe(false)
    })
  })

  test('a value in it that is shown as it is written is held as one', () => {
    add(texts, '<xmp><b>Ada</b></xmp>', false, ['<b>Ada</b>'])
    readMarkup(texts)
    expect(passes('<b>Ada</b>')).toBe(false)
    expect(isMadeOf('<b>Ada</b>', [texts], line => holds(texts, -line))).toBe(true)
  })

  test.each([
    { name: 'no value, then as one', made: [[], ['<b>Ada</b>']], isValue: false },
    { name: 'a value, then with none', made: [['<b>Ada</b>'], []], isValue: false },
    { name: 'another value, then as one', made: [['b'], ['<b>Ada</b>']], isValue: false },
    { name: 'a value, then with another', made: [['<b>Ada</b>'], ['b']], isValue: false },
    { name: 'a value both times', made: [['<b>Ada</b>', 'b'], ['<b>Ada</b>']], isValue: true },
    { name: 'a value in it, then as one', made: [['Ada'], ['<b>Ada</b>']], isValue: true },
    { name: 'a value, then with one in it', made: [['<b>Ada</b>'], ['Ada']], isValue: true },
    { name: 'another value between', made: [['Ada'], ['b'], ['<b>Ada</b>']], isValue: false },
    {
      name: 'one of two values changed',
      made: [
        ['Ada', 'b'],
        ['Bea', 'b']
      ],
      isValue: false
    }
  ])(
    'one that is made again, with $name, is a value only where it is each time',
    ({ made, isValue }) => {
      for (const values of made) {
        add(texts, '<b>Ada</b>', values.length === 0, values)
      }
      readMarkup(texts)
      expect(passes('Ada')).toBe(!isValue)
      expect(isMadeOf('Ada', [texts], line => holds(texts, -line))).toBe(isValue)
    }
  )

  describe('that is made with other values each time', () => {
    test('it is read once it was with as many as may wait', () => {
      for (let count = 0; count < 1000; count++) {
        add(texts, '<b>Ada</b>', false, [`${count}`])
        add(texts, '<b>Ada</b>', false, [`${count}`])
      }
      expect([...texts.unread.values()].at(0)?.values).toHaveLength(1000)
      add(texts, '<b>Ada</b>', false, ['1000'])
      expect(texts.unread.size).toBe(0)
    })

    test('it is read once there is much to read of those', () => {
      const much = 'Acme '.repeat(1 << 16)
      for (const value of ['b', 'c', 'd', 'e']) {
        add(texts, '<b>Ada</b>', false, [value, value + much])
      }
      expect(texts.unread.size).toBe(1)
      add(texts, '<b>Ada</b>', false, ['f', `f${much}`])
      expect(texts.unread.size).toBe(0)
    })
  })

  test('that is whole, it takes in none', () => {
    give('<a title="Open it">it</a>')
    readMarkup(texts)
    expect(texts.takesTags).toBe(false)
  })

  describe('that grows', () => {
    const start = `<b>${'Acme '.repeat(200)}</b>`

    /**
     * What the text that waits grew from.
     *
     * @returns How long each text was, or `undefined` when none waits.
     */
    const lengths = (): number[] | undefined => [...texts.unread.values()].at(0)?.lengths

    test('it waits in place of the one it grew from, given again or not', () => {
      for (const text of [start, start, `${start}Mail`, `${start}Mail`, `${start}Mail &amp; me`]) {
        give(text)
      }
      expect([...texts.unread.keys()]).toEqual([`${start}Mail &amp; me`])
      expect(lengths()).toEqual([start.length, start.length + 'Mail'.length])
    })

    test('it is read once it grew from as many as may wait', () => {
      let text = start
      give(text)
      for (let count = 1; count < 1000; count++) {
        text += `\n<i>${count}</i>`
        give(text)
      }
      expect(lengths()).toHaveLength(999)
      give(`${text}\n<i>1000</i>`)
      expect(lengths()).toBeUndefined()
    })

    test('it is read once there is much of it to read again, in lines that go on', () => {
      const much = 'Acme '.repeat(1 << 16)
      for (const count of [1, 2]) {
        give(start + much.repeat(count))
      }
      expect(lengths()).toHaveLength(1)
      give(start + much.repeat(3))
      expect(lengths()).toBeUndefined()
    })

    test('one that stopped in a tag before may take in a tag still', () => {
      give(`${start}<a title="Open`)
      give(`${start}<a title="Open it">it</a>`)
      expect(lengths()).toHaveLength(1)
      readMarkup(texts)
      expect(texts.takesTags).toBe(true)
    })

    test('what one of a fixed number ended in before is not known for good', () => {
      give(`${start}Ada`)
      give(`${start}Ada and Bea`)
      add(texts, `${start}Ada and Bea`, true)
      readMarkup(texts)
      expect(missed(['Ada', 'Ada and Bea'])).toEqual([])
      for (let index = 0; index < 2 * RECENT; index++) {
        give(`Row ${index}`)
      }
      expect(missed(['Ada', 'Ada and Bea'])).toEqual(['Ada'])
    })

    test('a line it had before is not read again', () => {
      const much = `${'Acme '.repeat(1 << 13)}\n`
      for (let count = 1; count <= 20; count++) {
        give(start + much.repeat(count))
      }
      expect(lengths()).toHaveLength(19)
    })
  })
})

describe('several lines', () => {
  test.each([
    { name: 'a line feed', text: 'First line\nLast line' },
    { name: 'a carriage return', text: 'First line\rLast line' },
    { name: 'both', text: 'First line\r\nLast line' }
  ])(
    'each line of a text broken with $name is one, as a page that breaks it holds it',
    ({ text }) => {
      give(text)
      expect(missed(['First line', 'Last line', text, 'Last line\nFirst line'])).toEqual([])
      expect(passes('First')).toBe(false)
      expect(passes('First line\nAnother\nLast line')).toBe(false)
    }
  )

  test('each line that is one of a value the text was made with is held as that', () => {
    const [name, address] = ['Ada', 'Main Street 1\nLondon']
    add(texts, `To ${name}\n${address}\n${name}`, false, [name, address])
    const shown = ['To Ada', 'Main Street 1', 'London', 'Ada']
    expect(shown.filter(line => passes(line))).toEqual(['To Ada'])
    expect(shown.filter(line => isMadeOf(line, [texts], one => holds(texts, -one)))).toEqual(
      shown.slice(1)
    )
  })

  test('a line may be made of several texts', () => {
    give('Log')
    give('Ready')
    give('12:00 Started\n12:01 Ready')
    expect(passes('Log: 12:00 Started\n12:01 Ready (Ready)')).toBe(true)
    expect(passes('Log of 12:00 Started\n12:01 Ready')).toBe(false)
  })
})

describe('the texts given last', () => {
  test('of those with a value, the ones given last are known, and every one without a value', () => {
    add(texts, 'Save', true)
    give('Row a')
    for (let index = 0; index < RECENT - 1; index++) {
      give(`Row ${index}`)
    }
    expect(missed(['Save', 'Row a', 'Row 0', `Row ${RECENT - 2}`])).toEqual([])
    // One given again is not among the oldest any more.
    give('Row a')
    for (let index = RECENT; index < 2 * RECENT - 1; index++) {
      give(`Row ${index}`)
    }
    expect(missed(['Save', 'Row a', `Row ${RECENT}`, `Row ${2 * RECENT - 2}`])).toEqual([])
    expect(passes('Row 0')).toBe(false)
    // One that was forgotten is no part of a longer text either.
    expect(passes('Row 0, Save')).toBe(false)
    expect(passes('Row a, Save')).toBe(true)
  })

  test('no fewer of them are known at any moment than at least', () => {
    const forgotten: number[] = []
    for (let index = 1; index <= 2 * RECENT + 1; index++) {
      give(`Row ${index}`)
      if (index >= RECENT && !passes(`Row ${index - RECENT + 1}`)) {
        forgotten.push(index)
      }
    }
    expect(forgotten).toEqual([])
  })

  test('a text without a letter takes the place of none', () => {
    give('Ada')
    for (let index = 0; index <= 2 * RECENT; index++) {
      give(String(index))
    }
    expect(passes('Ada')).toBe(true)
  })
})

describe('a text that grows', () => {
  // The lines of a log, no two of which are the same.
  const line = (index: number): string =>
    `12:00 GET /api/items/${index} served in ${index % 97} ms\n`
  const lines = (count: number): string =>
    Array.from({ length: count }, (_, index) => line(index)).join('')

  test('a log given again at each line it grows by passes, at each of them', () => {
    let log = ''
    for (let index = 0; index < 300; index++) {
      log += line(index)
      give(log)
      expect(passes(log)).toBe(true)
    }
    // Beside a name, and with what a message says after it.
    give('Log of the server')
    give('12 items served')
    expect(missed([`Log of the server:\n${log}`, `${log}\n12 items served`])).toEqual([])
    expect(missed([`12 items served\n${log}`, `${log}${log}`])).toEqual([])
    const shown = [`${log}Waiting`, `Waiting\n${log}`]
    expect(missed(shown)).toEqual(shown)
  })

  test('only what is new of a text given again is looked at', () => {
    const log = lines(1000)
    give(log)
    expect(lookedAt(() => give(log + line(1000)))).toBe(line(1000).length)
    // As much as the last line, where that goes on.
    give(`${log}Wait`)
    expect(lookedAt(() => give(`${log}Waiting for more`))).toBe('Waiting for more'.length)
    expect(missed([line(1000), 'Wait', 'Waiting for more'])).toEqual([])
    // From the longest one held that it starts with, whichever was given last or first.
    give(lines(500))
    for (const end of ['Waiting for more or less', 'Waiting for more or less to come']) {
      expect(lookedAt(() => give(log + end))).toBe(end.length)
    }
  })

  test('only what is new of a value in it is looked at, and held as one', () => {
    const start = 'The log\n'
    const log = lines(1000)
    add(texts, start + log, false, [log])
    const longer = `${log}Wait`
    expect(lookedAt(() => add(texts, start + longer, false, [longer]))).toBeLessThan(20)
    expect(lookedAt(() => add(texts, start + longer, false, [longer]))).toBeLessThan(20)
    // Given again with nothing new.
    add(texts, `${start}${longer}\n`, false, [`${longer}\n`])
    expect(lookedAt(() => add(texts, `${start}${longer}\n`, false, [`${longer}\n`]))).toBeLessThan(
      20
    )
    expect(passes('Wait')).toBe(false)
    expect(isMadeOf('Wait', [texts], line => holds(texts, -line))).toBe(true)
  })

  test('a text is known by the lines it had before it grew', () => {
    give(`${lines(100)}Wait`)
    give(`${lines(100)}Waiting`)
    expect(missed(['Wait', 'Waiting', `${lines(100)}Wait`])).toEqual([])
    expect(passes('Waited')).toBe(false)
  })

  test('texts that grow side by side are each looked at from where they were', () => {
    const logs = Array.from({ length: 8 }, (_, index) => `Log ${index}\n${lines(100)}`)
    logs.forEach(give)
    expect(lookedAt(() => logs.forEach(log => give(`${log}Done`)))).toBe(8 * 'Done'.length)
  })

  test('it is held in place of the one it grew from, beside the others', () => {
    const [one, other] = [`One\n${lines(100)}`, `Other\n${lines(100)}`]
    for (const text of [one, other, `${other}Wait`, `${other}Waiting`]) {
      give(text)
    }
    expect(texts.long.map(({ text }) => text)).toEqual([one, `${other}Waiting`])
  })

  test('no more long texts are held than a few, the ones given last', () => {
    const logs = Array.from({ length: 9 }, (_, index) => `Log ${index}\n${lines(100)}`)
    const held = (): string[] => texts.long.map(({ text }) => text)
    logs.forEach(give)
    expect(held()).toEqual(logs.slice(1))
    expect(missed(logs)).toEqual([])
    give('a'.repeat(999))
    expect(held()).toEqual(logs.slice(1))
    give('a'.repeat(1000))
    expect(held()).toEqual([...logs.slice(2), 'a'.repeat(1000)])
  })

  test('the lines of one that is known for good are, whatever it is given beside', () => {
    const terms = lines(100)
    give(terms)
    add(texts, terms, true)
    give(`${terms}Done`)
    for (let index = 0; index < 2 * RECENT; index++) {
      give(`Row ${index}`)
    }
    expect(passes(line(0))).toBe(true)
    expect(passes('Done')).toBe(false)
  })

  test('the lines of a long text that is given again and again stay known', () => {
    const terms = lines(100)
    let log = `The log\n${lines(100)}`
    for (let round = 0; round < 30; round++) {
      log += `Line ${round}\n`
      give(terms)
      give(log)
      for (let index = 0; index < RECENT / 10; index++) {
        give(`Row ${round}-${index}`)
      }
    }
    expect(passes('Row 0-0')).toBe(false)
    expect(missed([line(0), 'The log', 'Line 0', 'Line 29'])).toEqual([])
  })
})
