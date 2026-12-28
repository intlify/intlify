import { beforeEach, describe, expect, test, vi } from 'vite-plus/test'

import {
  add,
  holdMessage,
  holds,
  isMadeOf,
  LONG,
  noTexts,
  ownOf,
  readMarkup,
  RECENT
} from '../src/texts.ts'

import type { Texts } from '../src/texts.ts'

// What a page holds of a text that is set as HTML is told by the tests in
// `markup.test.ts`, and by those in `dom` for what only a browser reads.

let texts = noTexts()

beforeEach(() => {
  texts = noTexts()
})

/**
 * Give the page a text of a message that shows none of the values it is given
 * as it is given.
 *
 * @param text - The text.
 */
function give(text: string): void {
  write(text, [])
}

/**
 * Give the page a text a message writes.
 *
 * @param text - The text, with each value between {@link marked | the marks}.
 * @param values - What the message is given.
 */
function write(text: string, values: readonly unknown[]): void {
  const own = ownOf(texts, text, values)
  add(texts, text, false, own)
  holdMessage(texts, text, own)
}

/**
 * Give the page a text that is all of a value, as an option of a markup is
 * that a message was given.
 *
 * @param value - The value.
 */
function giveValue(value: string): void {
  add(texts, value, false, '')
}

/**
 * A value as a message shows it.
 *
 * @param value - The value.
 * @returns The value between the marks that keep its direction apart.
 */
function marked(value: string): string {
  return `\u2068${value}\u2069`
}

/**
 * Whether a line is known as one of the values the texts were made with.
 *
 * @param line - The line.
 * @returns Whether it is.
 */
function isValue(line: string): boolean {
  return isMadeOf(line, [texts], one => holds(texts, -one))
}

/**
 * Whether a line is known itself, and not by what it is made of.
 *
 * @param line - The line.
 * @param sign - Less than zero to ask for one of the values the texts were made with.
 * @returns Whether it is.
 */
function isHeld(line: string, sign = 1): boolean {
  const asked: number[] = []
  isMadeOf(line, [texts], one => asked.push(one) > 0)
  return holds(texts, sign * asked[0])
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
    expect([texts.recent.size, texts.lengths.size]).toEqual([0, 0])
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
    write(`Saved by ${marked('Ada')}`, ['Ada'])
    write(marked('Ada'), ['Ada'])
    const [saved, ada] = texts.recent
    expect([saved > 0, ada < 0]).toEqual([true, true])
    expect(passes('Saved by Ada')).toBe(true)
    expect(passes('Ada')).toBe(false)
    expect(isValue('Ada')).toBe(true)
  })

  test.each([
    { text: `${marked('Ada')} ${marked('Bea')}`, line: 'Ada Bea' },
    { text: `${marked('Bea')}, ${marked('Ada')}`, line: 'Bea, Ada' },
    { text: `(${marked('Ada')})`, line: '(Ada)' },
    { text: `@${marked('Ada')}: ${marked('5')}`, line: '@Ada: 5' },
    { text: '\u2066Ada\u2069 · \u2067Bea\u2069', line: 'Ada · Bea' }
  ])('one with no letter or digit but those of values is held as one: $line', ({ text, line }) => {
    write(text, ['Ada', 'Bea', 5])
    expect([passes(line), isValue(line)]).toEqual([false, true])
  })

  test.each([
    { text: `${marked('Ada')} & co ${marked('Bea')}`, line: 'Ada & co Bea' },
    { text: `Ada ${marked('Bea')}`, line: 'Ada Bea' },
    // Such as one chosen by a value that is spelled as it is.
    { text: 'Ada', line: 'Ada' },
    // What starts or ends as a value does is none.
    { text: marked('Ada!'), line: 'Ada!' },
    { text: marked('@Ada'), line: '@Ada' },
    // A date or an amount, which the message writes as its locale does.
    { text: marked('May 5'), line: 'May 5' },
    { text: `${marked('Ada')}, ${marked('5/7/26')}`, line: 'Ada, 5/7/26' },
    { text: `${marked('Ada')}: ${marked('$5.00')}`, line: 'Ada: $5.00' }
  ])('one with a letter or a digit that is of none is its own: $line', ({ text, line }) => {
    write(text, ['Ada', 'Bea', 5])
    expect([passes(line), isValue(line)]).toEqual([true, false])
  })

  test.each([
    { text: `${marked('Status')}: ${marked('Ada')}`, line: 'Status: Ada' },
    { text: `${marked('Ada')} (${marked(`Seen by ${marked('Bea')}`)})`, line: 'Ada (Seen by Bea)' }
  ])('one with a text of a message among its values is its own: $line', ({ text, line }) => {
    const seen = `Seen by ${marked('Bea')}`
    give('Status')
    write(seen, ['Bea'])
    write(text, ['Ada', 'Status', seen])
    expect([passes(line), isValue(line)]).toEqual([true, false])
    expect(passes('Ada')).toBe(false)
  })

  test.each([
    { name: 'a text', user: 'Ada' },
    { name: 'a text as long as the shortest long one', user: 'A'.repeat(LONG - 12) },
    { name: 'a long text', user: `Ada${' or Bea'.repeat(200)}` }
  ])(
    'one with $name of a message is its own but for the lines that are values there',
    ({ user }) => {
      // A line with no letter is no one's.
      const seen = `Seen by\n—\n${marked(user)}`
      write(seen, [user])
      write(`(${marked(seen)})`, [seen])
      expect([isHeld('(Seen by'), isHeld('(Seen by', -1)]).toEqual([true, false])
      expect([isHeld(`${user})`), isHeld(`${user})`, -1)]).toEqual([false, true])
    }
  )

  test('one of a value that no message gave is held as one, though one gave this line of it', () => {
    give('Status')
    write(`(${marked('Status\nAda')})`, ['Status\nAda'])
    // `Status`, and then `(Status` and `Ada)`.
    expect([...texts.recent].map(Math.sign)).toEqual([1, -1, -1])
  })

  test.each([
    { name: 'spaces and marks of its own', value: ` Saved by ${marked('Ada')} ` },
    { name: 'a mark that closes none', value: 'Saved by\u2069 Ada' },
    { name: 'a mark that is not closed', value: 'Saved by \u2068Ada' }
  ])('one that is a value with $name is held as that too', ({ value }) => {
    write(marked(value), [value])
    expect([passes('Saved by Ada'), isValue('Saved by Ada')]).toEqual([false, true])
  })

  test('one of a value that shows another is held as one, whichever is given first', () => {
    const value = `Saved by ${marked('Ada')}`
    write(`${marked(value)} ${marked('Ada')}`, ['Ada', value])
    expect([passes('Saved by Ada Ada'), isValue('Saved by Ada Ada')]).toEqual([false, true])
  })

  test('one of a text that is all of a value is held as one', () => {
    giveValue('Saved by Ada')
    expect([passes('Saved by Ada'), isValue('Saved by Ada')]).toEqual([false, true])
  })

  test.each([
    { name: 'a number', given: 2, line: '2 × Ada' },
    { name: 'digits', given: '2', line: '2 × Ada' },
    { name: 'a date', given: '5/7/26', line: '5/7/26 × Ada' }
  ])(
    'one with $name is held as one of values, though a message gave the same',
    ({ given, line }) => {
      // Such as the part of a text in a markup, or a number written alone.
      give(String(given))
      write(`${marked(String(given))} × ${marked('Ada')}`, [given, 'Ada'])
      expect([passes(line), isValue(line)]).toEqual([false, true])
    }
  )

  test('one that is a text of its own too is held as both', () => {
    write(marked('Ada'), ['Ada'])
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
    write(`<xmp>${marked('<b>Ada</b>')}</xmp>`, ['<b>Ada</b>'])
    readMarkup(texts)
    expect([passes('<b>Ada</b>'), isValue('<b>Ada</b>')]).toEqual([false, true])
  })

  test.each([
    {
      text: `<p>${marked('<b>Ada</b> <i>Bea</i>')} said</p>`,
      own: ['said'],
      values: ['Ada', 'Bea']
    },
    { text: `<a title="${marked('Ada')}">Open</a>`, own: ['Open'], values: ['Ada'] },
    { text: `<p>Saved by\n${marked('Ada')}</p>`, own: ['Saved by'], values: ['Ada'] },
    { text: `<b>${marked('Ada')} and ${marked('Bea')}</b>`, own: ['Ada and Bea'], values: [] },
    // The name of a sign holds letters, and the sign none.
    { text: `<b>${marked('Ada')} &amp; ${marked('Bea')}</b>`, own: [], values: ['Ada & Bea'] }
  ])('a text in it is its own where a letter of it is no value: $text', ({ text, own, values }) => {
    write(text, ['Ada', 'Bea', '<b>Ada</b> <i>Bea</i>'])
    readMarkup(texts)
    const lines = [...own, ...values]
    expect(lines.filter(line => passes(line))).toEqual(own)
    expect(lines.filter(isValue)).toEqual(values)
  })

  test.each([
    { seen: `<b>${marked('Ada')}</b>`, own: [], values: ['Ada'] },
    { seen: '<b>\u2066Ada\u2069 \u2067Ada\u2069</b>', own: [], values: ['Ada Ada'] },
    { seen: `<b>${marked(`${marked('Ada')} Bea`)}</b>`, own: [], values: ['Ada Bea'] },
    { seen: `<b>${marked('Ada\nBea')}</b>`, own: [], values: ['Ada', 'Bea'] },
    { seen: `<b>${marked('Ada')} left</b>`, own: ['Ada left'], values: [] },
    { seen: `Seen by <b>${marked('Ada')}</b>`, own: ['(Seen by'], values: ['Ada'] },
    { seen: `<a title="${marked('Ada')}">Open</a>`, own: ['Open'], values: ['Ada'] },
    { seen: `<i title="Seen by ${marked('Ada')}"></i>`, own: ['Seen by Ada'], values: [] },
    { seen: `<p\ntitle="${marked('Ada')}"\n>Open</p>`, own: ['Open'], values: ['Ada'] },
    // The name of a sign holds letters, and the sign none.
    { seen: `${marked('Ada')} &amp; ${marked('Ada')}`, own: [], values: ['(Ada & Ada)'] },
    { seen: `${marked('Ada')} &amp; open`, own: ['(Ada & open)'], values: [] },
    // Where Safari may part a text, though no tag starts there.
    { seen: `${marked('Ada')} < open`, own: ['open)'], values: ['(Ada'] },
    { seen: `Due\n${marked('May 5')}, ${marked('Ada')}`, own: ['May 5, Ada)'], values: [] },
    // What the message wrote as its locale does is, and no name beside it.
    { seen: `${marked('May 5')}<br>${marked('Ada')}`, own: ['(May 5'], values: ['Ada)'] },
    { seen: `${marked('May 5')}, ${marked('Ada<br>Bea')}`, own: ['(May 5, Ada'], values: ['Bea)'] },
    // A tag may be on several lines, and have a name in each.
    {
      seen: `<i title="${marked('Ada\nBea')}"> ${marked('May 5')}</i>`,
      own: ['May 5'],
      values: ['Ada', 'Bea']
    }
  ])(
    'a text of a message in it is its own where it is so there: $seen',
    ({ seen, own, values }) => {
      write(seen, ['Ada', `${marked('Ada')} Bea`, 'Ada\nBea', 'Ada<br>Bea'])
      write(`<li>(${marked(seen)})</li>`, [seen])
      readMarkup(texts)
      const known = [...own, ...values].map(line => [line, isHeld(line), isHeld(line, -1)])
      expect(known.filter(([, isOwn]) => isOwn).map(([line]) => line)).toEqual(own)
      expect(known.filter(([, isOwn, isValue]) => !isOwn && isValue).map(([line]) => line)).toEqual(
        values
      )
    }
  )

  test('a text of a message that shows another is its own where that is', () => {
    const seen = `Seen by ${marked('Ada<br>Bea')}`
    write(seen, ['Ada<br>Bea'])
    write(`(${marked(seen)})`, [seen])
    write(`<li>"${marked(`(${marked(seen)})`)}"</li>`, [`(${marked(seen)})`])
    readMarkup(texts)
    expect([isHeld('"(Seen by Ada'), isHeld('Bea)"')]).toEqual([true, false])
    expect(isHeld('Bea)"', -1)).toBe(true)
  })

  test.each([
    {
      name: 'took its marks out of',
      change: (text: string) => text.replace(/[\u2066-\u2069]/gu, '')
    },
    { name: 'put with another', change: (text: string) => text.repeat(2) }
  ])('a text of a message that the code $name is a value where another shows it', ({ change }) => {
    const seen = `<b>${marked('Ada')}</b> left`
    write(seen, ['Ada'])
    write(`<li>(${marked(change(seen))})</li>`, [change(seen)])
    readMarkup(texts)
    const lines = ['Ada', 'left)']
    expect(lines.map(line => [isHeld(line), isHeld(line, -1)])).toEqual(
      lines.map(() => [false, true])
    )
  })

  test.each([
    { name: 'a text', user: 'Ada' },
    { name: 'a long text', user: `Ada${' or Bea'.repeat(200)}` }
  ])(
    'that $name was all of a value tells nothing of what it is where another shows it',
    ({ user }) => {
      const seen = `Seen by ${marked(user)}`
      const shown = (): string => ownOf(texts, marked(seen), [seen])
      giveValue(seen)
      expect(shown().trim()).toBe(marked(' '.repeat(seen.length)))
      write(seen, [user])
      const own = marked(`Seen by ${marked(' '.repeat(user.length))}`)
      expect(shown()).toBe(own)
      giveValue(seen)
      expect(shown()).toBe(own)
    }
  )

  test('a value in a text that another shows is one there, whatever marks it has', () => {
    const name = 'Ada\u2069 (\u2068admin'
    const seen = `<b>${marked(name)}</b> left`
    write(seen, [name])
    write(`<li>${marked(seen)}</li>`, [seen])
    readMarkup(texts)
    expect(['Ada (admin', 'left'].map(line => isHeld(line))).toEqual([false, true])
  })

  test('a list that is shown again in each longer one is its own but for the values', () => {
    const names = Array.from({ length: 100 }, (_, index) => `Ada ${index}`)
    let list = ''
    for (const name of names) {
      const longer = `${marked(list)}<li>${marked(name)}<i>is in</i></li>\n`
      write(longer, [list, name])
      list = longer
    }
    readMarkup(texts)
    expect(list.length).toBeGreaterThan(1000)
    expect(names.filter(name => isHeld(name))).toEqual([])
    expect(names.filter(name => !isHeld(name, -1))).toEqual([])
    // The last one is so where it goes on, and where it is read as HTML at once.
    write(`${marked(list)}and ${marked('Bea')}`, [list, 'Bea'])
    write(`<ul>${marked(list)}</ul>`, [list])
    readMarkup(texts)
    expect(['is in', 'and Bea', 'Ada 99', 'Bea'].map(line => isHeld(line))).toEqual([
      true,
      true,
      false,
      false
    ])
  })

  test.each([
    { name: 'the message ended a line of it with', start: '' },
    { name: 'the message ended a line of it with, after an empty one', start: '\n' }
  ])('an answer that grows in it is a value, though it has a tag $name', ({ start }) => {
    for (const answer of ['<p>Ada', '<p>Ada</p>\n<p>Bea', '<p>Ada</p>\n<p>Bea</p>']) {
      // Shown alone too, which each message does that is given it.
      write(marked(start + answer), [start + answer])
      write(`<p>${marked(start + answer)}</p>`, [start + answer])
    }
    readMarkup(texts)
    const lines = ['Ada', 'Bea']
    expect(lines.map(line => [passes(line), isValue(line)])).toEqual(lines.map(() => [false, true]))
  })

  describe('that is made again', () => {
    const text = `<b>${marked('Ada')}</b>`

    const [ofAda, ofNone, asOne] = [ownOf(noTexts(), text, ['Ada']), text, '']

    test.each([
      { name: 'with a value in it, then as one', made: [ofAda, asOne], isOwn: false },
      { name: 'as a value, then with one in it', made: [asOne, ofAda], isOwn: false },
      { name: 'with no value, then as one', made: [ofNone, asOne], isOwn: true },
      { name: 'as a value, then with none', made: [asOne, ofNone], isOwn: true },
      { name: 'with no value in between', made: [ofAda, ofNone, asOne], isOwn: true }
    ])('$name, it is a value only where it is each time', ({ made, isOwn }) => {
      made.forEach(own => add(texts, text, own === ofNone, own))
      readMarkup(texts)
      expect([passes('Ada'), isValue('Ada')]).toEqual([isOwn, !isOwn])
    })

    test('with another value each time, each is its own where it was once', () => {
      const names = `<b>${marked('Ada')}</b> <i>${marked('Bea')}</i> <u>${marked('Cid')}</u>`
      write(names, ['Bea', 'Cid'])
      write(names, ['Ada', 'Cid'])
      readMarkup(texts)
      expect(['Ada', 'Bea', 'Cid'].map(name => passes(name))).toEqual([true, true, false])
      expect(isValue('Cid')).toBe(true)
    })

    test('it waits once, however many times that is', () => {
      for (let count = 0; count < 2000; count++) {
        write(text, ['Ada', `${count}`])
      }
      expect([...texts.unread.keys()]).toEqual([text])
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

    test('what a value ended in before is one too', () => {
      giveValue(`${start}Ada`)
      giveValue(`${start}Ada and Bea`)
      expect(lengths()).toHaveLength(1)
      readMarkup(texts)
      expect(['Ada', 'Ada and Bea'].filter(isValue)).toEqual(['Ada', 'Ada and Bea'])
      expect(['Ada', 'Ada and Bea'].filter(line => passes(line))).toEqual([])
    })

    test.each([
      { name: 'one that was no value', before: [give] },
      { name: 'one that was both', before: [give, giveValue] }
    ])('a value waits beside $name, and is none of it', ({ before }) => {
      before.forEach(giveIt => giveIt(`${start}Ada`))
      const longer = `${start}Ada and Bea`
      giveValue(longer)
      expect([...texts.unread.keys()]).toEqual([`${start}Ada`, longer])
      readMarkup(texts)
      expect([passes('Ada'), passes('Ada and Bea')]).toEqual([true, false])
      expect(isValue('Ada and Bea')).toBe(true)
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

  test.each(['\n', '\r', '\r\n'])(
    'each line that is one of a value the text was made with is held as that, after %j',
    end => {
      const [name, address] = ['Ada', `Main Street 1${end}London`]
      const lines = [
        `To ${marked(name)}`,
        marked(address),
        marked(name),
        'Bye',
        marked(address),
        'Bye'
      ]
      write(lines.join(end), [name, address])
      const shown = ['To Ada', 'Main Street 1', 'London', 'Ada', 'Bye']
      expect(shown.filter(line => passes(line))).toEqual(['To Ada', 'Bye'])
      expect(shown.filter(isValue)).toEqual(['Main Street 1', 'London', 'Ada'])
    }
  )

  test('a line that a value starts or ends in is its own where it goes on with a letter', () => {
    const value = 'Main Street 1\nLondon\nUK'
    write(`To ${marked(value)} (${marked('Ada')})`, [value, 'Ada'])
    const shown = ['To Main Street 1', 'London', 'UK (Ada)']
    expect(shown.filter(line => passes(line))).toEqual(['To Main Street 1'])
    expect(shown.filter(isValue)).toEqual(['London', 'UK (Ada)'])
  })

  test('a value may be a line of some millions of letters', () => {
    const page = '頁'.repeat(1 << 23)
    const own = ownOf(texts, `See\n${marked(page)}`, [page])
    expect(own).toHaveLength(page.length + 6)
    expect(own.replaceAll(' ', '')).toBe('See\n\u2068\u2069')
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

  test('one is known where another shows it for as long as it is one of them, or is shown', () => {
    const [shown, left] = ['Main Street 1\nLondon', 'Baker Street 2\nLondon']
    give(shown)
    give(left)
    const own = (value: string): string => ownOf(texts, marked(value), [value])
    for (let index = 0; index < 1 << 13; index++) {
      give(`Row ${index}`)
      if (index % 1000 === 0) {
        own(shown)
      }
    }
    expect(own(shown)).toBe(marked(shown))
    expect(own(left)).toBe(marked('              \n      '))
    expect(texts.short.size).toBe(1 << 12)
  })

  test('a long one is known so too', () => {
    const text = (name: string): string => `${name}\n${'and so on '.repeat(100)}`
    give(text('Shown'))
    give(text('Left'))
    const own = (value: string): string => ownOf(texts, marked(value), [value])
    for (let index = 0; index < 20; index++) {
      give(text(`Row ${index}`))
      own(text('Shown'))
    }
    expect(own(text('Shown'))).toBe(marked(text('Shown')))
    expect(own(text('Left'))).toBe(marked(text('Left').replace(/./gu, ' ')))
    expect(texts.long).toHaveLength(8)
    // It is held as a long one alone, however short it is for one.
    give('A'.repeat(LONG))
    expect(texts.short.size).toBe(0)
  })

  test('one with no letter of its own takes the place of none, nor does one that is no message', () => {
    add(texts, 'Open', false)
    give('2')
    write(marked('Ada'), ['Ada'])
    write(`${marked('Ada')}: 2`, ['Ada'])
    expect(texts.short.size).toBe(0)
    give('Save')
    expect([...texts.short.keys()]).toEqual(['Save'])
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

  test('only what is new of one that is a value is looked at, and held as one', () => {
    const log = lines(1000)
    giveValue(log)
    const longer = `${log}Wait`
    const often = (text: string): number => lookedAt(() => giveValue(text))
    expect(often(longer)).toBe('Wait'.length)
    expect(often(longer)).toBe('Wait'.length)
    expect(often(`${longer}\n`)).toBe('Wait\n'.length)
    expect(often(`${longer}\n`)).toBe(0)
    expect([passes('Wait'), isValue('Wait')]).toEqual([false, true])
  })

  test('one that is a value has nothing of another that is longer', () => {
    giveValue(lines(100))
    giveValue(`Stop here.\n${'Wait here.\n'.repeat(500)}`)
    expect([line(99), 'Stop here.'].filter(isValue)).toEqual([line(99), 'Stop here.'])
  })

  test('what is new of one that has a value in it is told from one', () => {
    const log = lines(100)
    write(`${marked(log)}Sent`, [log])
    write(`${marked(log)}Sent\n${marked('Ada')}\nBye`, [log, 'Ada'])
    const shown = [line(99), 'Sent', 'Ada', 'Bye']
    expect(shown.filter(one => passes(one))).toEqual(['Sent', 'Bye'])
    expect(shown.filter(isValue)).toEqual([line(99), 'Ada'])
  })

  test.each([
    { name: 'no value, then as one', ways: [give, giveValue] },
    { name: 'a value, then as none', ways: [giveValue, give] }
  ])('one given as $name is known as both, in each of its lines', ({ ways }) => {
    const log = lines(100)
    for (const giveIt of ways) {
      giveIt(log)
      giveIt(`${log}Stop\nWait`)
    }
    const shown = [line(0), line(99), 'Stop', 'Wait']
    expect(missed(shown)).toEqual([])
    expect(shown.filter(isValue)).toEqual(shown)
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
