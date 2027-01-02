import { afterEach, beforeEach, describe, expect, test, vi } from 'vite-plus/test'

import { mayHoldTag } from '../../src/markup.ts'
import {
  besides,
  givenLocales,
  hasPassed,
  isRecording,
  kept,
  recorded,
  recordOf
} from '../../src/passed.ts'
import { shownIn } from '../../src/shown.ts'
import { noTexts, RECENT } from '../../src/texts.ts'

import type * as Record from '../../src/passed.ts'
import type { Besides } from '../../src/passed.ts'
import type { LocaleModule } from 'virtual:intlify/locales'

/** What a call of a generated function records its failures through. */
const context = { fail: () => {}, timeZone: 'UTC' }

/**
 * The text of a call's one value, between the characters that keep it apart
 * from the direction of the text around it.
 *
 * @param slots - The call's values.
 * @returns The text.
 */
function valueOf(slots: readonly unknown[]): string {
  const [value] = slots
  return `\u2068${typeof value === 'number' ? value.toFixed() : (value as string)}\u2069`
}

/**
 * Those of `texts` that did not pass, which a test expects to be none.
 *
 * @param texts - The texts.
 * @param locale - The locale to ask for, if any.
 * @returns The texts.
 */
function missed(texts: readonly string[], locale?: string): string[] {
  return texts.filter(text => !hasPassed(text, locale))
}

/**
 * A locale's module, as a development build generates it, by handle:
 *
 * 0. a text without a parameter
 * 1. a text with the value `$name`, which it keeps apart from its own direction
 * 2. one assembled into nodes: `Read the {#link title=|Open it|}guide{/link}, {$name}{#icon count=2/}`
 *
 * @param locale - The locale.
 * @param texts - The text of the first message, and what the second says before the value.
 * @returns The module.
 */
function moduleOf(locale: string, [text, greeting]: readonly [string, string]): LocaleModule {
  return {
    locale,
    parameters: [[], ['name'], ['name']],
    kinds: [[], ['text'], ['text']],
    messages: [() => text, slots => greeting + valueOf(slots), null],
    parts: [
      null,
      null,
      slots => [
        'Read the ',
        [0, 'link', ['title', 'Open it']],
        'guide',
        [1, 'link'],
        ', ',
        valueOf(slots),
        [2, 'icon', ['count', 2, 'label', undefined]]
      ]
    ]
  }
}

/**
 * Another copy of the module.
 *
 * @param name - What tells it from the others.
 * @returns What it exports.
 */
async function copyOf(name: string): Promise<typeof Record> {
  const { href } = new URL('../../src/passed.ts', import.meta.url)
  return (await import(/* @vite-ignore */ `${href}?${name}`)) as typeof Record
}

/** Forget what passed on this page, as a page that loads again does. */
function forget(): void {
  Reflect.deleteProperty(globalThis, Symbol.for('intlify.passed'))
}

beforeEach(forget)
afterEach(forget)

describe('isRecording', () => {
  test('a page no module of a development build gave a text has no record', () => {
    expect(isRecording()).toBe(false)
  })

  test('a page that keeps a value has one', () => {
    kept('Ada')
    expect(isRecording()).toBe(true)
  })

  test('a page that is checked has one', () => {
    recordOf()
    expect(isRecording()).toBe(true)
  })
})

describe('kept', () => {
  test('a string is given back, and passed', () => {
    expect(kept('Ada')).toBe('Ada')
    expect(hasPassed('Ada')).toBe(true)
  })

  test.each<{ what: string; value: unknown; shown: readonly string[] }>([
    { what: 'an error', value: new TypeError('No answer'), shown: ['TypeError: No answer'] },
    { what: 'an address', value: new URL('https://a.example/b'), shown: ['https://a.example/b'] },
    { what: 'a list', value: ['Ada', 'Bea'], shown: ['Ada,Bea'] },
    { what: 'nothing', value: undefined, shown: ['undefined'] },
    {
      what: 'HTML a policy made',
      value: { toString: () => '<p>Read <b>it</b></p>' },
      shown: ['Read ', 'it']
    }
  ])('$what is given back, and what a page shows of it passed', ({ value, shown }) => {
    expect(missed(shown)).toEqual(shown)
    expect(kept(value)).toBe(value)
    expect(missed(shown)).toEqual([])
  })

  test('a value that no page can show is given back', () => {
    const value: unknown = Object.create(null)
    expect(kept(value)).toBe(value)
  })

  test('a string of the source is known for good, and one a page is given is not', () => {
    kept('Acme', true)
    kept('Ada')
    for (let index = 0; index < 2 * RECENT; index++) {
      kept(`Row ${index}`)
    }
    expect(hasPassed('Acme')).toBe(true)
    expect(hasPassed('Ada')).toBe(false)
  })

  describe('a text a message gave', () => {
    const en = moduleOf('en', ['Save', 'Hello '])
    const ja = moduleOf('ja', ['保存', 'こんにちは '])
    const greet = (module: LocaleModule, name: string): string =>
      recorded(module).messages[1]?.([name], context) ?? ''

    /**
     * Have a message of `en` give a text with a value in it.
     *
     * @param write - What writes the text with the value.
     * @param value - The value.
     */
    const give = (write: (value: string) => string, value: string): void => {
      const messages: LocaleModule['messages'] = [null, slots => write(valueOf(slots)), null]
      recorded({ ...en, messages }).messages[1]?.([value], context)
    }

    test('one that is passed on is no text of another locale', () => {
      expect(kept(greet(en, 'Ada'))).toBe('Hello \u2068Ada\u2069')
      kept(greet(ja, 'Ada'))
      expect(hasPassed('Hello Ada')).toBe(true)
      expect(hasPassed('Hello Ada', 'en')).toBe(true)
      expect(hasPassed('Hello Ada', 'ja')).toBe(false)
    })

    test('it is that of the other locale however many are given before it is passed on, and after', () => {
      const text = greet(en, 'Ada')
      const others = Array.from({ length: 1000 }, (_, index) => greet(en, `Bea ${index}`))
      kept(text)
      others.forEach(other => kept(other))
      others.forEach((_, index) => greet(ja, `Bea ${index}`))
      expect([text, ...others].filter(other => hasPassed(other, 'ja'))).toEqual([])
      expect(missed([text, ...others], 'en')).toEqual([])
    })

    test('a value a page is given that is the same is not told from it', () => {
      kept('Hello Ada')
      expect(hasPassed('Hello Ada', 'ja')).toBe(true)
      greet(en, 'Ada')
      expect(hasPassed('Hello Ada', 'ja')).toBe(false)
      expect(hasPassed('Hello Ada: 3', 'ja')).toBe(false)
      // Until the locale's own message gives it too.
      greet(moduleOf('ja', ['保存', 'Hello ']), 'Ada')
      expect(hasPassed('Hello Ada', 'ja')).toBe(true)
    })

    test('a string of the source that is the same stays as written', () => {
      greet(en, 'Ada')
      kept('Hello Ada', true)
      greet(ja, 'Ada')
      expect(hasPassed('Hello Ada', 'ja')).toBe(true)
    })

    test('a value a message shows as it is given stays as written', () => {
      // `guide` is a text of the message, and `Ada` is its value.
      recorded(en).parts?.[2]?.(['Ada'], context)
      kept('Ada')
      kept('guide')
      expect(hasPassed('Ada', 'ja')).toBe(true)
      expect(hasPassed('guide', 'ja')).toBe(false)
    })

    test('one with a value that is a part of it does not stay as written', () => {
      const text = greet(en, 'Ada')
      kept('Hello')
      kept(text)
      greet(ja, 'Ada')
      expect(hasPassed('Hello Ada', 'ja')).toBe(false)
    })

    test('a value a message shows as it is given is held as one, and not for good', () => {
      recorded(en).parts?.[2]?.(['Ada'], context)
      const { lasting, recent } = recordOf().given.get('en') ?? noTexts()
      expect(lasting.size).toBe(0)
      expect([...recent].filter(line => line < 0)).toHaveLength(1)
    })

    test.each<{ where: string; write: (value: string) => string; value: string }>([
      { where: 'a line of its own', write: value => `Hello\n${value}`, value: 'Ada' },
      { where: 'an element', write: value => `Hello <b>${value}</b>`, value: 'Ada' },
      { where: 'an attribute', write: value => `<b title="${value}">Hello</b>`, value: 'Ada' },
      {
        where: 'an element, itself HTML',
        write: value => `<b>${value}</b>`,
        value: 'R&amp;D <i>it</i>'
      }
    ])('a value it shows as it is given in $where stays as written', ({ write, value }) => {
      give(write, value)
      kept(value)
      expect(
        missed(
          ['Ada', 'R&D', 'it'].filter(line => hasPassed(line)),
          'ja'
        )
      ).toEqual([])
      expect(hasPassed('Hello', 'ja')).toBe(false)
    })

    test.each<{ what: string; write: NonNullable<LocaleModule['messages'][number]>; line: string }>(
      [
        {
          what: 'two values',
          write: slots => `${valueOf(slots)} ${valueOf(slots.slice(1))}`,
          line: 'Ada Bea'
        },
        {
          what: 'two values in an element',
          write: slots => `<b>${valueOf(slots)} ${valueOf(slots.slice(1))}</b>`,
          line: 'Ada Bea'
        },
        { what: 'a value and signs', write: slots => `(@${valueOf(slots)})`, line: '(@Ada)' }
      ]
    )('a line it makes of $what alone stays as written', ({ write, line }) => {
      const module = { ...en, parameters: [['first', 'last']], messages: [write], parts: [null] }
      recorded(module).messages[0]?.(['Ada', 'Bea'], context)
      kept(line)
      expect(hasPassed(line, 'ja')).toBe(true)
    })

    test.each<{ as: string; write: (text: string) => Partial<LocaleModule> }>([
      { as: 'one text', write: text => ({ messages: [() => 'Status', () => text] }) },
      {
        as: 'a part of one that is made into nodes',
        write: text => ({ messages: [() => 'Status', null], parts: [null, () => [text]] })
      }
    ])('a line it makes of the texts of others is of their locale, as $as', ({ write }) => {
      const parameters = [[], ['label', 'name']]
      const text = `${valueOf(['Status'])}: ${valueOf(['Ada'])}`
      const { messages, parts } = recorded({ ...en, parameters, ...write(text) })
      const slots = [messages[0]?.([], context), 'Ada']
      messages[1]?.(slots, context)
      parts?.[1]?.(slots, context)
      kept('Status: Ada')
      expect(hasPassed('Status: Ada')).toBe(true)
      expect(hasPassed('Status: Ada', 'ja')).toBe(false)
    })

    test('a text of it that is spelled as the value it is chosen by is no value', () => {
      const messages: LocaleModule['messages'] = [
        ([status]) => (status === 'active' ? 'active' : 'inactive')
      ]
      recorded({ ...en, parameters: [['status']], messages, parts: [null] }).messages[0]?.(
        ['active'],
        context
      )
      kept('active')
      expect(hasPassed('active', 'ja')).toBe(false)
    })

    test('each line of an answer stays as written, given to a markup as it grows', () => {
      const { parts } = recorded({
        ...en,
        parameters: [['html']],
        messages: [null],
        parts: [([html]) => [[2, 'tip', ['html', html as string]]]]
      })
      const start = `${'<p>Read this first.</p>'.repeat(100)}<p>`
      for (const line of ['Ada', 'Ada and Bea']) {
        parts?.[0]?.([start + line], context)
        kept(line)
      }
      expect(missed(['Ada', 'Ada and Bea'], 'ja')).toEqual([])
    })

    test('what a value it shows as it is given grows by stays as written too', () => {
      const log = Array.from({ length: 100 }, (_, index) => `Row ${index} was added\n`).join('')
      for (const value of [log, `${log}Do`, `${log}Done`]) {
        give(text => `The log\n${text}`, value)
        kept(value)
      }
      expect(hasPassed(`${log}Done`, 'ja')).toBe(true)
      expect(hasPassed('The log', 'ja')).toBe(false)
    })

    test('a value of one that starts with all of another stays as written too', () => {
      const body = Array.from({ length: 100 }, (_, index) => `<p>Row <b>${index}</b></p>`).join('')
      const signed: LocaleModule['messages'] = [
        null,
        slots => valueOf(slots),
        slots => `${valueOf(slots)}<b>${valueOf(slots.slice(1))}</b>`
      ]
      const { messages } = recorded({ ...en, messages: signed })
      messages[1]?.([body], context)
      messages[2]?.([body, 'Ada'], context)
      kept('Ada')
      expect(hasPassed('Ada', 'ja')).toBe(true)
    })

    test('a line that a reference in a value ends stays as written, and the next one does not', () => {
      const html = (value: string): string => `<p>${value} left</p>`
      give(html, 'Ada&#10;Bea')
      kept(html('Ada&#10;Bea'))
      expect(hasPassed('Ada', 'ja')).toBe(true)
      expect(hasPassed('Bea left', 'ja')).toBe(false)
    })

    test.each([
      { what: 'a line break', value: 'Ada\nBea' },
      { what: 'a U+0000', value: 'Ada\0Bea' }
    ])('what it says after a value with $what does not stay as written', ({ value }) => {
      const text = (name: string): string => `${name} left`
      give(text, value)
      kept(text(value))
      expect(hasPassed('Ada', 'ja')).toBe(true)
      expect(hasPassed('Bea left', 'ja')).toBe(false)
    })

    test('one that is a value of another message too is still of its locale', () => {
      const text = recorded(en).messages[0]?.([], context) ?? ''
      recorded(en).parts?.[2]?.([text], context)
      kept(text)
      expect(hasPassed('Save')).toBe(true)
      expect(hasPassed('Save', 'en')).toBe(true)
      expect(hasPassed('Save', 'ja')).toBe(false)
    })

    test('a value of a message that another one shows is still a value', () => {
      const messages: LocaleModule['messages'] = [slots => `Hello,\n${valueOf(slots)}`, valueOf]
      const module = recorded({ ...en, parameters: [['name'], ['text']], messages })
      const hello = module.messages[0]?.(['Ada'], context) ?? ''
      kept(module.messages[1]?.([hello], context) ?? '')
      expect(hasPassed('Hello,', 'ja')).toBe(false)
      expect(hasPassed('Ada', 'ja')).toBe(true)
    })

    test.each([
      { what: 'a message', value: 'Save', isLeft: true },
      { what: 'a part of one', value: 'guide', isLeft: false },
      { what: 'an option of one', value: 'Open it', isLeft: false }
    ])(
      'a value beside another that is the same as $what is of its locale: $isLeft',
      ({ value, isLeft }) => {
        const both: LocaleModule['messages'][number] = ([name, role]) =>
          `${valueOf([name])} (${valueOf([role])})`
        const module = recorded({ ...en, messages: [() => 'Save', both, null] })
        module.messages[0]?.([], context)
        module.parts?.[2]?.(['Bea'], context)
        const text = module.messages[1]?.(['Ada', value], context) ?? ''
        kept(text)
        expect(hasPassed(text, 'ja')).toBe(!isLeft)
      }
    )

    test.each([
      { order: 'before it is one', calls: ['a text', 'an option'] },
      { order: 'after it was one', calls: ['an option', 'a text'] }
    ])(
      'HTML that is an option of a markup of another message too, $order, is still of its locale',
      ({ calls }) => {
        const text = '<b>Save</b>'
        const both = recorded({
          ...en,
          parameters: [[], ['html']],
          messages: [() => text, null],
          parts: [null, ([html]) => [[2, 'tip', ['html', html as string]]]]
        })
        for (const call of calls) {
          if (call === 'a text') {
            both.messages[0]?.([], context)
          } else {
            both.parts?.[1]?.([text], context)
          }
        }
        kept(text)
        expect(hasPassed('Save', 'en')).toBe(true)
        expect(hasPassed('Save', 'ja')).toBe(false)
      }
    )

    test('a value of HTML that is given as an option of a markup is still one', () => {
      const both = recorded({
        ...en,
        parameters: [['name'], ['html']],
        messages: [slots => `<b>${valueOf(slots)}</b>`, null],
        parts: [null, ([html]) => [[2, 'tip', ['html', html as string]]]]
      })
      const html = both.messages[0]?.(['Ada'], context) ?? ''
      both.parts?.[1]?.([html], context)
      kept('Ada')
      expect(hasPassed('Ada', 'ja')).toBe(true)
    })

    test('a value of a message of the locale is a text of it, kept or not', () => {
      recorded(ja).parts?.[2]?.(['Ada'], context)
      expect(hasPassed('Ada', 'ja')).toBe(true)
      expect(hasPassed('Ada', 'en')).toBe(false)
    })

    test('a line made of several is asked anew for a locale', () => {
      greet(en, 'Ada')
      greet(ja, 'Ada')
      expect(hasPassed('Hello Ada / Hello Ada')).toBe(true)
      expect(recordOf().made.recent.size).toBe(1)
      expect(hasPassed('Hello Ada / Hello Ada', 'ja')).toBe(false)
      expect(hasPassed('Hello Ada / Hello Ada', 'en')).toBe(true)
      expect(recordOf().made.recent.size).toBe(1)
    })

    test('one it is a part of stays as written', () => {
      kept(`${greet(en, 'Ada')}, welcome`)
      greet(ja, 'Ada')
      expect(hasPassed('Hello Ada, welcome', 'ja')).toBe(true)
      expect(hasPassed('Hello Ada', 'ja')).toBe(false)
    })
  })
})

describe('recorded', () => {
  test('a module gives the same as before', () => {
    const module = moduleOf('en', ['Save', 'Hello '])
    const given = recorded(module)
    expect(given.messages[0]?.([], context)).toBe('Save')
    expect(given.messages[1]?.(['Ada'], context)).toBe('Hello \u2068Ada\u2069')
    expect(given.parts?.[2]?.(['Ada'], context)).toEqual(module.parts?.[2]?.(['Ada'], context))
    expect(given).toEqual({
      ...module,
      messages: [expect.any(Function), expect.any(Function), null],
      parts: [null, null, expect.any(Function)]
    })
  })

  test('a module of a build that assembles nothing still has no parts', () => {
    const { parts: _, ...module } = moduleOf('en', ['Save', 'Hello '])
    expect(recorded(module).parts).toBeUndefined()
  })

  test('a generated function is given what the runtime gives it', () => {
    const write = vi.fn<NonNullable<LocaleModule['messages'][number]>>(() => 'Save')
    const parts = vi.fn<NonNullable<NonNullable<LocaleModule['parts']>[number]>>(() => ['Save'])
    const given = recorded({
      ...moduleOf('en', ['Save', 'Hello ']),
      messages: [write],
      parts: [parts]
    })
    const slots = ['Ada'] as const
    given.messages[0]?.(slots, context)
    given.parts?.[0]?.(slots, context)
    expect(write.mock.calls).toEqual([[slots, context]])
    expect(parts.mock.calls).toEqual([[slots, context]])
  })

  test('a text passes once a message gives it, not before', () => {
    const given = recorded(moduleOf('en', ['Save', 'Hello ']))
    expect(hasPassed('Save')).toBe(false)
    given.messages[0]?.([], context)
    expect(hasPassed('Save')).toBe(true)
    expect(hasPassed('Hello Ada')).toBe(false)
    given.messages[1]?.(['Ada'], context)
    expect(hasPassed('Hello Ada')).toBe(true)
  })

  test('each text of a message assembled into nodes passes, those of its options too', () => {
    recorded(moduleOf('en', ['Save', 'Hello '])).parts?.[2]?.(['Ada'], context)
    expect(missed(['Read the ', 'Open it', 'guide', 'Ada'])).toEqual([])
    // The name of a markup or of an option is no text of the message.
    const names = ['link', 'title', 'icon', 'count', 'label', 'undefined']
    expect(missed(names)).toEqual(names)
  })
})

describe('givenLocales', () => {
  test('a locale is one once a message of it gave a text', () => {
    const en = recorded(moduleOf('en', ['Save', 'Hello ']))
    const ja = recorded(moduleOf('ja', ['保存', 'こんにちは ']))
    expect(givenLocales()).toEqual([])
    ja.messages[0]?.([], context)
    expect(givenLocales()).toEqual(['ja'])
    en.messages[0]?.([], context)
    ja.messages[1]?.(['Ada'], context)
    expect(givenLocales()).toEqual(['ja', 'en'])
  })

  test('a value kept as written is of no locale', () => {
    kept('Ada')
    expect(givenLocales()).toEqual([])
  })
})

describe('hasPassed', () => {
  /**
   * The texts that wait to be read as HTML.
   *
   * @param locale - The locale whose texts to ask for; the values kept as written without it.
   * @returns The texts.
   */
  function waiting(locale?: string): string[] {
    const { given, written } = recordOf()
    return [...(locale === undefined ? written : given.get(locale)!).unread.keys()]
  }

  test('a text given besides has for the one who asks with it, and for no other', () => {
    kept('Ada')
    recorded(moduleOf('en', ['You', ''])).messages[0]?.([], context)
    const beside = besides(['Inbox', 'Q&amp;A', ' has left'])
    const shown = ['Inbox', 'Q&A', 'Ada has left', 'You has left', 'Bea has left']
    const passed = (given?: Besides): string[] =>
      shown.filter(text => hasPassed(text, undefined, false, given))
    for (let time = 0; time < 2; time++) {
      expect(passed(beside)).toEqual(['Inbox', 'Q&A', 'Ada has left', 'You has left'])
      expect(passed()).toEqual([])
    }
  })

  test('each text given besides has, however many they are', () => {
    const beside = besides(Array.from({ length: 2 * RECENT + 1 }, (_, n) => `Row ${n}`))
    for (const text of ['Row 0', `Row ${RECENT}`, `Row ${2 * RECENT}`]) {
      expect(hasPassed(text, undefined, false, beside)).toBe(true)
    }
  })

  describe('each text of a template given besides has', () => {
    /**
     * The texts of a page that are not as they should be: each passes with
     * what the source spells of it, and none does without.
     *
     * @param template - The HTML of the page, with a `${}` for each value.
     * @param value - Each value of it.
     * @param spelled - What the source spells of it, where each value is a U+0000.
     * @returns How many texts the page has, and the ones that are not so.
     */
    function mistaken(
      template: string,
      value: string,
      spelled: readonly string[] = [template.replaceAll('${}', '\0')]
    ): { count: number; texts: string[] } {
      const page = new DOMParser().parseFromString(template.replaceAll('${}', value), 'text/html')
      const shown = shownIn(page)
      const beside = besides(spelled)
      const texts = shown
        .filter(one => {
          const mayHold = mayHoldTag(one)
          const isPassed = hasPassed(one.text, undefined, mayHold, beside)
          return !isPassed || hasPassed(one.text, undefined, mayHold)
        })
        .map(({ text }) => text)
      return { count: shown.length, texts }
    }

    test.each([
      { where: 'before a text', template: '<li class="row-${}">Open</li>', count: 1 },
      { where: 'in a text', template: '<li>${} items</li>', count: 1 },
      { where: 'in a value a reader is told', template: "<b title='${} items'>Open</b>", count: 2 },
      { where: 'before such a value', template: '<i id="${}" title="Later">Open</i>', count: 2 },
      { where: 'with no quotes', template: '<i id=${} title="Later">Open</i>', count: 2 },
      { where: 'for attributes', template: '<input ${} placeholder="Search">', count: 1 },
      {
        where: 'in several tags',
        template: '<p lang="${}">Read <a id="${}">the guide</a> first',
        count: 3
      }
    ])('with a value $where', ({ template, count }) => {
      expect(mistaken(template, '3')).toEqual({ count, texts: [] })
    })

    test('with a value for the name of a tag', () => {
      const template = '<${} title="Later">Open</${}>'
      expect(mistaken(template, 'b')).toEqual({ count: 2, texts: [] })
    })

    test.each([
      { from: 'after a value', template: '<li class="${}">Open</li>', spelled: ['">Open\0'] },
      {
        from: 'after a value without quotes',
        template: '<li class=${}>Open</li>',
        // As a sign alone may be one of a text, the start of a tag comes with it.
        spelled: ['>Open\0', '<x-x >Open\0']
      },
      {
        from: 'before an attribute',
        template: '<li lang="${}" title="Later">Open</li>',
        spelled: ['\0title="Later">Open\0'],
        count: 2
      }
    ])(
      'with what the code adds of it from within a tag on, $from',
      ({ template, spelled, count = 1 }) => {
        expect(mistaken(template, '3', spelled)).toEqual({ count, texts: [] })
      }
    )
  })

  test.each([
    { text: 'Settings > Privacy', shown: 'Settings > Privacy' },
    { text: '> Privacy', shown: '> Privacy' },
    { text: '\0 > Privacy', shown: '3 > Privacy' }
  ])('a part of $shown given besides has not, as its sign alone is no tag', ({ text, shown }) => {
    const beside = besides([text])
    const all = [shown, 'Settings', 'Privacy']
    expect(all.map(one => hasPassed(one, undefined, false, beside))).toEqual([true, false, false])
  })

  test('a letter given besides is a part of no word', () => {
    const beside = besides(['S', 'A', 'V', 'E', '年'])
    const shown = ['A', 'A: 3', 'S/A', 'SAVE', 'SA', '年年']
    expect(shown.map(text => hasPassed(text, undefined, false, beside))).toEqual([
      true,
      true,
      true,
      false,
      false,
      true
    ])
  })

  test('a letter given besides may end a word, as that of a plural does', () => {
    const beside = besides(['\0 item\0', 's'])
    const shown = ['3 items', '3 itemss', '3 itemsets']
    expect(shown.map(text => hasPassed(text, undefined, false, beside))).toEqual([
      true,
      false,
      false
    ])
  })

  test('a letter the page was given is a part of a word, as an initial is', () => {
    kept('J')
    kept('D')
    expect(hasPassed('JD', undefined, false, besides(['Inbox']))).toBe(true)
  })

  test('with a locale, a text of another locale has not', () => {
    recorded(moduleOf('en', ['Save', 'Hello '])).messages[0]?.([], context)
    recorded(moduleOf('ja', ['保存', 'こんにちは '])).messages[0]?.([], context)
    expect(hasPassed('Save')).toBe(true)
    expect(hasPassed('保存')).toBe(true)
    expect(hasPassed('Save', 'en')).toBe(true)
    expect(hasPassed('Save', 'ja')).toBe(false)
    expect(hasPassed('保存', 'ja')).toBe(true)
    expect(hasPassed('保存 (Save)')).toBe(true)
    expect(hasPassed('保存 (Save)', 'ja')).toBe(false)
  })

  test('with a locale, a value kept as written has', () => {
    kept('Ada')
    recorded(moduleOf('ja', ['保存', 'こんにちは '])).messages[0]?.([], context)
    expect(hasPassed('Ada', 'ja')).toBe(true)
    expect(hasPassed('Ada: 保存', 'ja')).toBe(true)
  })

  test('with a locale, a long text that passed as one of another has not', () => {
    const { messages } = recorded(moduleOf('en', ['Save', 'Hello ']))
    const text = messages[1]!(['Ada '.repeat(500)], context)
    recorded(moduleOf('ja', ['保存', 'こんにちは '])).messages[0]?.([], context)
    expect(hasPassed(text)).toBe(true)
    expect(hasPassed(`${text}(Save)`, 'ja')).toBe(false)
    expect(hasPassed(text, 'ja')).toBe(false)
    expect(hasPassed(text, 'en')).toBe(true)
  })

  test('with a locale, a text of another locale has not where a page is given it as HTML', () => {
    const { messages } = recorded(moduleOf('en', ['<b>Fish</b> &amp; chips', '']))
    kept(messages[0]!([], context))
    recorded(moduleOf('ja', ['魚', ''])).messages[0]?.([], context)
    expect(hasPassed('Fish', 'ja')).toBe(false)
    expect(missed(['Fish', '& chips'], 'en')).toEqual([])
    expect(missed(['Fish', '& chips'])).toEqual([])
  })

  test.each(['<b>Ada</b>', '<b>Ada', '<b>Ada <', '<b>Ada</', '<b title="Ada'])(
    'with a locale, a value a message shows as it is given has where a page is given it as HTML: %s',
    value => {
      recorded(moduleOf('en', ['', ''])).parts?.[2]?.([value], context)
      kept(value)
      expect(hasPassed('Ada', 'ja')).toBe(true)
    }
  )

  test('with a locale, a value that ends in the start of a tag has as a page shows it', () => {
    recorded(moduleOf('en', ['', ''])).parts?.[2]?.(['<b>Ada <'], context)
    kept('Ada <')
    expect(hasPassed('Ada <', 'ja')).toBe(true)
  })

  test('with a locale, a value given to an element that ends in the start of a tag has too', () => {
    const { parts } = recorded({
      ...moduleOf('en', ['', '']),
      parts: [null, null, ([title]) => [[0, 'link', ['title', title as string]], 'guide']]
    })
    parts?.[2]?.(['<b>Ada <'], context)
    kept('<b>Ada <')
    expect(missed(['Ada', 'Ada <'], 'ja')).toEqual([])
  })

  test('a locale no message gave a text in has none', () => {
    kept('Ada')
    expect(hasPassed('Ada', 'fr')).toBe(true)
    expect(hasPassed('Save', 'fr')).toBe(false)
    expect(givenLocales()).toEqual([])
  })

  test('of the texts of a message with a value, the ones given last have, and every one without', () => {
    const { messages } = recorded(moduleOf('en', ['Save', 'Row ']))
    messages[0]?.([], context)
    for (let index = 0; index < 2 * RECENT; index++) {
      messages[1]?.([index], context)
    }
    expect(hasPassed('Row 0')).toBe(false)
    expect(missed(['Save', `Row ${RECENT}`, `Row ${2 * RECENT - 1}`])).toEqual([])
  })

  describe('a text with a tag in it, once HTML stopped in one', () => {
    const texts = ['Open the<b class=', 'Open\nthe</p>', '<b class=']

    beforeEach(() => {
      kept('<p>Read <a title="Open')
    })

    test('it has where a tag may be text, whatever else is in it', () => {
      expect(texts.filter(text => !hasPassed(text, undefined, true))).toEqual([])
    })

    test('it has not anywhere else', () => {
      expect(missed(texts)).toEqual(texts)
    })

    test('one without a tag has not', () => {
      const others = ['Open the', 'Open < the', 'Q&A']
      expect(others.filter(text => !hasPassed(text, undefined, true))).toEqual(others)
    })
  })

  test('a text with a tag in it has not once HTML given besides stopped in one', () => {
    const beside = besides(['<title>Bea'])
    const shown = ['Bea', 'Open the<b class=']
    expect(shown.map(text => hasPassed(text, undefined, true, beside))).toEqual([true, false])
  })

  test('with a locale, a text with a tag in it has not where HTML of another stopped in one', () => {
    for (const [locale, text] of [['en', '<a title="Open'] as const, ['ja', '保存'] as const]) {
      recorded(moduleOf(locale, [text, ''])).messages[0]?.([], context)
    }
    const text = 'Open the<b class='
    expect([undefined, 'en', 'ja'].map(locale => hasPassed(text, locale, true))).toEqual([
      true,
      true,
      false
    ])
  })

  test('each text of a value that is markup has, as a page that is given it as HTML holds it', () => {
    const value = '<b title="Open now">Fish</b> &amp; chips'
    kept(value)
    expect(missed([value, 'Fish', ' & chips', 'Open now', 'Fish & chips'])).toEqual([])
    expect(hasPassed('chips')).toBe(false)
  })

  test.each(['', '0', 'Hi'])('each cell of the rows of a table has, after "%s"', first => {
    kept(`${first}<tr><td>Ada</td><td title="Open now">Bea</td></tr>`)
    expect(missed([first, 'Ada', 'Bea', 'Open now'])).toEqual([])
  })

  test('each line of a text in markup has', () => {
    kept('<pre>First line\nLast line</pre>')
    expect(missed(['First line', 'Last line', 'First line\nLast line'])).toEqual([])
  })

  test('a text is read as HTML once the page shows what no text is, and not before', () => {
    const texts = ['Fish &amp; chips', '<b>Salt</b>']
    texts.forEach(text => kept(text))
    expect(missed(texts)).toEqual([])
    expect(waiting()).toEqual(texts)
    expect(hasPassed('Fish & chips')).toBe(true)
    expect(waiting()).toEqual([])
    expect(hasPassed('Salt')).toBe(true)
  })

  test('a text of a message is not read as HTML before either, unless a locale is asked for', () => {
    recorded(moduleOf('en', ['<b>Save</b>', ''])).messages[0]?.([], context)
    kept('Ada')
    expect(hasPassed('Ada')).toBe(true)
    expect(waiting('en')).toEqual(['<b>Save</b>'])
    expect(hasPassed('Ada', 'en')).toBe(true)
    expect(waiting('en')).toEqual([])
  })

  test('the values and the texts of each locale that wait are read as HTML together', () => {
    kept('<b>Acme</b> Mail')
    recorded(moduleOf('en', ['Fish &amp; chips', ''])).messages[0]?.([], context)
    recorded(moduleOf('ja', ['塩 &amp; 酢', ''])).messages[0]?.([], context)
    expect(hasPassed('塩 & 酢')).toBe(true)
  })

  test('no more values wait to be read as HTML than a few', () => {
    for (let index = 0; index <= 1000; index++) {
      kept(`<b>Row ${index}</b>`)
    }
    expect(waiting()).toEqual([])
    expect(missed(['Row 0', 'Row 1000'])).toEqual([])
    kept(`<b>${'a'.repeat(2 ** 20)}</b>`)
    expect(waiting()).toEqual([])
    kept('<b>Row</b>')
    expect(waiting()).toEqual(['<b>Row</b>'])
  })

  test('a string of the source that is markup is known for good, whatever else gives it', () => {
    kept('<b>Acme</b> Mail', true)
    kept('<b>Acme</b> Mail')
    expect(waiting()).toEqual(['<b>Acme</b> Mail'])
    expect(missed(['Acme', 'Mail'])).toEqual([])
    for (let index = 0; index < 2 * RECENT; index++) {
      kept(`Row ${index}`)
    }
    expect(missed(['Acme', 'Mail', 'Acme Mail'])).toEqual([])
  })

  test('markup the page is given is forgotten with the others, given again or grown', () => {
    const log = '<p>Line</p>'.repeat(100)
    for (const value of [
      '<b>Twice</b>',
      '<b>Twice</b>',
      `${log}Sending`,
      `${log}Sending<p>Sent</p>`
    ]) {
      kept(value)
    }
    const texts = ['Twice', 'Line', 'Sending', 'Sent']
    expect(missed(texts)).toEqual([])
    for (let index = 0; index < 2 * RECENT; index++) {
      kept(`Row ${index}`)
    }
    expect(missed(texts)).toEqual(texts)
  })

  test('a long string of the source that is markup is, with or without one that grows from it', () => {
    const terms = '<p>Terms</p>'.repeat(100)
    const more = '<h1>More</h1>'
    for (const isLiteral of [false, true, false]) {
      kept(more + terms, isLiteral)
    }
    kept(`${more + terms}<p>And more</p>`)
    expect(missed(['Terms', 'More', 'And more'])).toEqual([])
    for (let index = 0; index < 2 * RECENT; index++) {
      kept(`Row ${index}`)
    }
    expect(missed(['Terms', 'More'])).toEqual([])
    expect(hasPassed('And more')).toBe(false)
  })

  describe('markup that grows', () => {
    const start = '<p>Fish &amp; chips</p>'.repeat(100)

    test('it is read as HTML once, as it is last', () => {
      const texts = [1, 2, 3, 4].map(count => `${start}${'<p>Salt</p>'.repeat(count)}`)
      texts.forEach(text => kept(text))
      expect(waiting()).toEqual([texts[3]])
      expect(missed(['Salt', 'Fish & chips'])).toEqual([])
    })

    test('what each text it was before ended in is known, with what it is last', () => {
      const texts = ['Ada &amp;', 'Ada &amp; Bea', '<p>Salt</p>', '<p>Salt</p>Eve'].map(
        end => start + end
      )
      texts.forEach(text => kept(text))
      expect(waiting()).toEqual([texts[1], texts[3]])
      expect(missed(['Ada &', 'Ada & Bea', 'Salt', 'Eve'])).toEqual([])
      expect(hasPassed('Ada')).toBe(false)
    })

    test.each([
      { end: 'Ada', next: ' and Bea', text: 'Ada' },
      { end: '<b>Hi</b> Ada', next: ' and Bea', text: 'Ada' },
      { end: '<pre>Hi\nA &amp; B', next: ' and C', text: 'A & B' },
      { end: 'Ada <b title="Hi', next: '">Bea</b>', text: 'Ada' },
      { end: '<code>(a) => a > bit', next: ' + 1', text: '(a) => a > bit' },
      { end: '<b title="2 > 1">Hi, Ada', next: ' and Bea', text: 'Hi, Ada' },
      { end: "<b title='2 > 1'>Hi, Ada", next: ' and Bea', text: 'Hi, Ada' },
      { end: '<!-- a note -->Hi, Ada', next: ' and Bea', text: 'Hi, Ada' }
    ])(
      'a page that holds it as it was, ending in $end, holds no other text',
      ({ end, next, text }) => {
        kept(start + end)
        kept(start + end + next)
        expect(missed([text, 'Fish & chips'])).toEqual([])
        expect(hasPassed(text.slice(0, -1))).toBe(false)
      }
    )
  })

  test('the page has one record for every copy of the module', async () => {
    const copy = await copyOf('copy')
    expect(copy.kept).not.toBe(kept)
    copy.kept('Ada')
    expect(hasPassed('Ada')).toBe(true)
  })
})
