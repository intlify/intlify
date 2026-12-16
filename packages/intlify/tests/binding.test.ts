/// <reference lib="esnext.temporal" />

import { describe, expect, test, vi } from 'vite-plus/test'

import { bindingFor, IntlifyError, MessageError, slotValues } from '../src/binding.ts'

import type {
  DateTimeValue,
  FailurePolicy,
  FormatContext,
  ParameterKind,
  SlotValue
} from '../src/binding.ts'

import type { LocaleModule } from 'virtual:intlify/locales'

/**
 * A value as a generated message inserts it: the value, or the
 * placeholder's fallback value after recording why it failed.
 *
 * @param value - The value as the binding gives it.
 * @param slot - The parameter's slot.
 * @param fallback - The placeholder's fallback value.
 * @param context - The call's format context.
 * @returns The text the placeholder shows.
 */
function shown(value: SlotValue, slot: number, fallback: string, context: FormatContext): string {
  if (value === undefined) {
    context.fail('unresolved-variable', slot)
    return fallback
  }
  if (value === null) {
    context.fail('bad-operand', slot)
    return fallback
  }
  if (typeof value === 'number') {
    return new Intl.NumberFormat('en').format(value)
  }
  if (typeof value === 'object') {
    if ('currency' in value) {
      return new Intl.NumberFormat('en', { style: 'currency', currency: value.currency }).format(
        value.value
      )
    }
    return new Intl.DateTimeFormat('en', { timeZone: context.timeZone }).format(value.ms)
  }
  return value
}

/**
 * A locale's module: a message without parameters, one with `name`, one
 * with `count`, and one that reads `name` twice and `count` never.
 */
const module: LocaleModule = {
  locale: 'en',
  parameters: [[], ['name'], ['count'], ['count', 'name']],
  kinds: [[], ['text'], ['number'], ['number', 'text']],
  messages: [
    () => 'Save',
    (slots, context) => `Hello ⁨${shown(slots[0], 0, '{$name}', context)}⁩!`,
    (slots, context) => `⁨${shown(slots[0], 0, '{$count}', context)}⁩ messages`,
    (slots, context) =>
      `⁨${shown(slots[1], 1, '{$name}', context)}⁩ and ⁨${shown(slots[1], 1, '{$who}', context)}⁩`
  ]
}

const strict: FailurePolicy = { errors: 'throw', onError: () => undefined }

/**
 * The milliseconds of a date and time of the proleptic Gregorian calendar
 * read as UTC, for any year.
 *
 * @param year - The year.
 * @param month - The month, 1 to 12.
 * @param day - The day of the month.
 * @param hour - The hour.
 * @param minute - The minute.
 * @param second - The second.
 * @param millisecond - The millisecond.
 * @returns The milliseconds.
 */
function utc(
  year: number,
  month: number,
  day: number,
  hour = 0,
  minute = 0,
  second = 0,
  millisecond = 0
): number {
  const date = new Date(0)
  date.setUTCFullYear(year, month - 1, day)
  date.setUTCHours(hour, minute, second, millisecond)
  return date.getTime()
}

/**
 * A policy that reports, and the errors it was given.
 *
 * @returns The policy and the list it gives each error to.
 */
function reporting(): { policy: FailurePolicy; errors: MessageError[] } {
  const errors: MessageError[] = []
  return { policy: { errors: 'report', onError: error => errors.push(error) }, errors }
}

describe('bindingFor', () => {
  test('gives one frozen handle for each message', () => {
    const { handles } = bindingFor(module, strict, 'UTC')
    expect(handles).toHaveLength(4)
    expect(Object.isFrozen(handles)).toBe(true)
    expect(handles.every(handle => Object.isFrozen(handle))).toBe(true)
  })

  test('the binding is frozen', () => {
    expect(Object.isFrozen(bindingFor(module, strict, 'UTC'))).toBe(true)
  })

  test('formats a message without parameters', () => {
    const { format, handles } = bindingFor(module, strict, 'UTC')
    expect(format(handles[0], 0)).toBe('Save')
  })

  test('formats a message with its values in slot order', () => {
    const { format, handles } = bindingFor(module, strict, 'UTC')
    expect(format(handles[1], 0, { name: 'Ada' })).toBe('Hello ⁨Ada⁩!')
  })

  test("refuses another binding's handle, naming the use", () => {
    const { format } = bindingFor(module, strict, 'UTC')
    const other = bindingFor(module, strict, 'UTC')
    expect(() => format(other.handles[0], 7)).toThrow(
      new IntlifyError("use 7: the handle is not one of this Localizer's")
    )
  })

  test('formats a message with a number', () => {
    const { format, handles } = bindingFor(module, strict, 'UTC')
    expect(format(handles[2], 0, { count: 1234 })).toBe('⁨1,234⁩ messages')
  })
})

describe('bindingFor, by the forms a message is built in', () => {
  /** A module whose second message only a use that assembles it reads. */
  const assembled: LocaleModule = {
    ...module,
    parameters: [[], []],
    kinds: [[], []],
    messages: [() => 'Save', null],
    parts: [null, () => [[0, 'b'], 'Bold', [1, 'b']]],
    markup: [null, ['b']]
  }

  test('refuses to format a message to text that no use formats to text', () => {
    const { format, handles } = bindingFor(assembled, strict, 'UTC')
    expect(() => format(handles[1], 3)).toThrow(
      new IntlifyError('use 3: the message is not built to be formatted to text')
    )
  })

  test.each<{ kind: string; module: LocaleModule; handle: number }>([
    { kind: 'a module without parts', module, handle: 0 },
    { kind: 'a message without parts', module: assembled, handle: 0 },
    {
      kind: 'a message whose parts have no markup names',
      module: { ...assembled, markup: [null, null] },
      handle: 1
    }
  ])('refuses to assemble $kind', ({ module: built, handle }) => {
    const { nodes, handles } = bindingFor(built, strict, 'UTC')
    expect(() => nodes(handles[handle], 2, {})).toThrow(
      new IntlifyError('use 2: the message is not built to be assembled into nodes')
    )
  })

  test('refuses to assemble where the platform has no DOM', () => {
    const { nodes, handles } = bindingFor(assembled, strict, 'UTC')
    expect(() => nodes(handles[1], 2, { b: () => undefined })).toThrow(
      new IntlifyError('use 2: this platform has no DOM to assemble nodes in')
    )
  })

  test("refuses another binding's handle when it assembles, naming the use", () => {
    const { nodes } = bindingFor(assembled, strict, 'UTC')
    const other = bindingFor(assembled, strict, 'UTC')
    expect(() => nodes(other.handles[1], 6, {})).toThrow(
      new IntlifyError("use 6: the handle is not one of this Localizer's")
    )
  })
})

describe('bindingFor, when a value fails', () => {
  test('throws the failure under the strict entry, naming the use, the type and the parameter', () => {
    const { format, handles } = bindingFor(module, strict, 'UTC')
    const thrown = (() => {
      try {
        format(handles[2], 5, { count: '1234' })
      } catch (error) {
        return error
      }
      return undefined
    })()
    expect(thrown).toBeInstanceOf(MessageError)
    expect(thrown).toBeInstanceOf(IntlifyError)
    expect(thrown).toMatchObject({
      name: 'MessageError',
      message: 'use 5: the value of count is not a finite number (bad-operand)',
      type: 'bad-operand',
      parameter: 'count',
      locale: 'en',
      use: 5
    })
  })

  test('returns the text with fallback values under the recovering entry, reporting each failure', () => {
    const { policy, errors } = reporting()
    const { format, handles } = bindingFor(module, policy, 'UTC')
    expect(format(handles[3], 2, { count: 1, name: 3 })).toBe('⁨{$name}⁩ and ⁨{$who}⁩')
    expect(
      errors.map(({ type, parameter, locale, use }) => [type, parameter, locale, use])
    ).toEqual([
      ['bad-operand', 'name', 'en', 2],
      ['bad-operand', 'name', 'en', 2]
    ])
    expect(errors[0].message).toBe(
      'use 2: the value of name is a number, but the message formats it as text with {$name :string} (bad-operand)'
    )
  })

  test('throws the first failure the message recorded under the strict entry', () => {
    const twice: LocaleModule = {
      ...module,
      messages: [
        ...module.messages.slice(0, 3),
        (slots, context) =>
          `${shown(slots[0], 0, '{$count}', context)} ${shown(slots[1], 1, '{$name}', context)}`
      ]
    }
    const { format, handles } = bindingFor(twice, strict, 'UTC')
    expect(() => format(handles[3], 6, { count: undefined, name: 3 })).toThrow(
      'use 6: the value of count is undefined or null (unresolved-variable)'
    )
  })

  test.each<{ kind: string; value: unknown }>([
    { kind: 'undefined', value: undefined },
    { kind: 'null', value: null }
  ])('takes a name given $kind as an unresolved variable', ({ value }) => {
    const { policy, errors } = reporting()
    const { format, handles } = bindingFor(module, policy, 'UTC')
    expect(format(handles[1], 0, { name: value })).toBe('Hello ⁨{$name}⁩!')
    expect(errors.map(error => [error.type, error.message])).toEqual([
      ['unresolved-variable', 'use 0: the value of name is undefined or null (unresolved-variable)']
    ])
    const thrown = bindingFor(module, strict, 'UTC')
    expect(() => thrown.format(thrown.handles[1], 0, { name: value })).toThrow(MessageError)
  })

  test('fails neither entry for a value the message does not read', () => {
    const { policy, errors } = reporting()
    const reported = bindingFor(module, policy, 'UTC')
    expect(reported.format(reported.handles[3], 0, { count: undefined, name: 'Ada' })).toBe(
      '⁨Ada⁩ and ⁨Ada⁩'
    )
    expect(errors).toEqual([])
    const thrown = bindingFor(module, strict, 'UTC')
    expect(thrown.format(thrown.handles[3], 0, { count: 'x', name: 'Ada' })).toBe('⁨Ada⁩ and ⁨Ada⁩')
  })

  test('never holds the value', () => {
    const { policy, errors } = reporting()
    const { format, handles } = bindingFor(module, policy, 'UTC')
    format(handles[2], 0, { count: 'secret' })
    expect(errors).toHaveLength(1)
    expect(JSON.stringify(errors[0])).not.toContain('secret')
    expect(errors[0].message).not.toContain('secret')
    expect(Object.values(errors[0])).not.toContain('secret')
  })

  test('reports after the text is established, so a handler may format again', () => {
    const seen: string[] = []
    let format: (handle: object, use: number, parameters?: unknown) => string = () => ''
    const binding = bindingFor(
      module,
      {
        errors: 'report',
        onError: error => seen.push(`${error.type}: ${format(binding.handles[0], 9)}`)
      },
      'UTC'
    )
    format = binding.format
    expect(binding.format(binding.handles[2], 1, { count: undefined })).toBe('⁨{$count}⁩ messages')
    expect(seen).toEqual(['unresolved-variable: Save'])
  })

  test('throws or reports what a message records, naming the use and the parameter', () => {
    const refusing: LocaleModule = {
      ...module,
      messages: [
        ...module.messages.slice(0, 2),
        (_slots, context) => {
          context.fail('unsupported-operation', 0)
          return '⁨{$count}⁩ messages'
        },
        module.messages[3]
      ]
    }
    const thrown = bindingFor(refusing, strict, 'UTC')
    expect(() => thrown.format(thrown.handles[2], 4, { count: 1 })).toThrow(MessageError)
    const { policy, errors } = reporting()
    const { format, handles } = bindingFor(refusing, policy, 'UTC')
    expect(format(handles[2], 4, { count: 1 })).toBe('⁨{$count}⁩ messages')
    expect(errors.map(error => error.message)).toEqual([
      'use 4: this platform cannot format count as the message asks (unsupported-operation)'
    ])
  })

  test('names why a value is not a date or a time', () => {
    const dated: LocaleModule = {
      locale: 'en',
      parameters: [['at']],
      kinds: [['date-time']],
      messages: [(slots, context) => `⁨${shown(slots[0], 0, '{$at}', context)}⁩`]
    }
    const { format, handles } = bindingFor(dated, strict, 'UTC')
    expect(() => format(handles[0], 4, { at: 1797206400000 })).toThrow(
      'use 4: the value of at is a number, not a date; give a Date for an instant (bad-operand)'
    )
    expect(() => format(handles[0], 4, { at: '2026-12-14 09:30' })).toThrow(
      'use 4: the value of at is a string, but not a date or a date and time as MF2 writes one, such as 2026-12-14T09:30:00 (bad-operand)'
    )
  })

  test('gives the generated message the time zone it binds', () => {
    const zoned: LocaleModule = {
      locale: 'en',
      parameters: [[]],
      kinds: [[]],
      messages: [(_slots, context) => context.timeZone]
    }
    const { format, handles } = bindingFor(zoned, strict, 'Asia/Tokyo')
    expect(format(handles[0], 0)).toBe('Asia/Tokyo')
  })

  test('names no parameter for a failure of a literal', () => {
    const literal: LocaleModule = {
      ...module,
      messages: [
        (_slots, context) => {
          context.fail('unsupported-operation', -1)
          return '⁨{|42|}⁩'
        },
        ...module.messages.slice(1)
      ]
    }
    const { policy, errors } = reporting()
    const { format, handles } = bindingFor(literal, policy, 'UTC')
    expect(format(handles[0], 8)).toBe('⁨{|42|}⁩')
    expect(errors.map(error => [error.type, error.parameter, error.message])).toEqual([
      [
        'unsupported-operation',
        '',
        'use 8: this platform cannot format a literal of the message as it asks (unsupported-operation)'
      ]
    ])
  })

  test.each<{ kind: string; parameters: unknown; reason: string }>([
    { kind: 'a missing name', parameters: {}, reason: 'use 3: the value of name is missing' },
    {
      kind: 'a name the message does not have',
      parameters: { name: 'x', extra: 'y' },
      reason: 'use 3: extra is not a parameter of this message'
    },
    {
      kind: 'no plain object',
      parameters: ['x'],
      reason: 'use 3: the parameters are not a plain object'
    }
  ])('throws $kind under either entry, as no value failure', ({ parameters, reason }) => {
    for (const policy of [strict, reporting().policy]) {
      const { format, handles } = bindingFor(module, policy, 'UTC')
      const call = () => format(handles[1], 3, parameters)
      expect(call).toThrow(new IntlifyError(reason))
      expect(call).not.toThrow(MessageError)
    }
  })
})

describe('slotValues', () => {
  test.each<{
    kind: string
    names: readonly string[]
    kinds: readonly ParameterKind[]
    parameters: unknown
    slots: SlotValue[]
  }>([
    {
      kind: 'the values in slot order',
      names: ['from', 'to'],
      kinds: ['text', 'text'],
      parameters: { to: 'b', from: 'a' },
      slots: ['a', 'b']
    },
    {
      kind: 'no parameter object for no names',
      names: [],
      kinds: [],
      parameters: undefined,
      slots: []
    },
    { kind: 'an empty object for no names', names: [], kinds: [], parameters: {}, slots: [] },
    {
      kind: 'an empty string',
      names: ['name'],
      kinds: ['text'],
      parameters: { name: '' },
      slots: ['']
    },
    {
      kind: 'an object without a prototype',
      names: ['name'],
      kinds: ['text'],
      parameters: Object.assign(Object.create(null), { name: 'x' }),
      slots: ['x']
    },
    {
      kind: 'a paired surrogate',
      names: ['name'],
      kinds: ['text'],
      parameters: { name: '😀' },
      slots: ['😀']
    },
    {
      kind: 'a finite number for a number name',
      names: ['count'],
      kinds: ['number'],
      parameters: { count: -1234.5 },
      slots: [-1234.5]
    },
    {
      kind: 'text and numbers together',
      names: ['count', 'name'],
      kinds: ['number', 'text'],
      parameters: { name: 'Ada', count: 3 },
      slots: [3, 'Ada']
    }
  ])('accepts $kind', ({ names, kinds, parameters, slots }) => {
    expect(slotValues(names, kinds, parameters, 0)).toEqual(slots)
  })

  test('keeps a negative zero as it is', () => {
    expect(Object.is(slotValues(['count'], ['number'], { count: -0 }, 0)[0], -0)).toBe(true)
  })

  test.each<{ kind: string; parameters: unknown; reason: string }>([
    { kind: 'no parameter object', parameters: undefined, reason: 'the value of name is missing' },
    { kind: 'null', parameters: null, reason: 'not a plain object' },
    { kind: 'an array', parameters: ['x'], reason: 'not a plain object' },
    { kind: 'an object of another class', parameters: new Map(), reason: 'not a plain object' },
    { kind: 'a missing value', parameters: {}, reason: 'the value of name is missing' },
    {
      kind: 'a name the message does not have',
      parameters: { name: 'x', extra: 'y' },
      reason: 'extra is not a parameter'
    },
    {
      kind: 'a symbol name',
      parameters: { [Symbol('s')]: 'x', name: 'x' },
      reason: 'a symbol'
    },
    {
      kind: 'an accessor',
      parameters: Object.defineProperty({}, 'name', { get: () => 'x', enumerable: true }),
      reason: 'an accessor'
    }
  ])('refuses $kind, naming the use', ({ parameters, reason }) => {
    expect(() => slotValues(['name'], ['text'], parameters, 3)).toThrow(`use 3: `)
    expect(() => slotValues(['name'], ['text'], parameters, 3)).toThrow(reason)
  })

  test.each<{ kind: string; value: unknown }>([
    { kind: 'a number', value: 1 },
    { kind: 'a string object', value: new String('x') },
    { kind: 'a lone high surrogate', value: '\ud800' },
    { kind: 'a lone low surrogate', value: '\udc00x' }
  ])('marks $kind for a text name as a value of another kind', ({ value }) => {
    expect(slotValues(['name'], ['text'], { name: value }, 0)).toEqual([null])
  })

  test.each<{ kind: string; value: unknown }>([
    { kind: 'a numeric string', value: '3' },
    { kind: 'NaN', value: Number.NaN },
    { kind: 'an infinity', value: Number.POSITIVE_INFINITY },
    { kind: 'a negative infinity', value: Number.NEGATIVE_INFINITY },
    { kind: 'a bigint', value: 3n },
    { kind: 'a number object', value: new Number(3) },
    { kind: 'a boolean', value: true }
  ])('marks $kind for a number name as a value of another kind', ({ value }) => {
    expect(slotValues(['count'], ['number'], { count: value }, 0)).toEqual([null])
  })

  test.each<{ kind: string; value: unknown }>([
    { kind: 'a string', value: 'Ada' },
    { kind: 'an empty string', value: '' },
    { kind: 'a finite number', value: -12.5 },
    { kind: 'zero', value: 0 }
  ])('accepts $kind for a name that takes text or a number', ({ value }) => {
    expect(slotValues(['name'], ['text-or-number'], { name: value }, 0)).toEqual([value])
  })

  test.each<{ kind: string; value: unknown }>([
    { kind: 'NaN', value: Number.NaN },
    { kind: 'an infinity', value: Number.POSITIVE_INFINITY },
    { kind: 'a boolean', value: false },
    { kind: 'a bigint', value: 3n },
    { kind: 'a string object', value: new String('x') },
    { kind: 'a lone surrogate', value: '\ud800' }
  ])(
    'marks $kind for a name that takes text or a number as a value of another kind',
    ({ value }) => {
      expect(slotValues(['name'], ['text-or-number'], { name: value }, 0)).toEqual([null])
    }
  )

  test('takes an amount as a frozen copy without a prototype, its currency in capitals', () => {
    const [amount] = slotValues(['price'], ['amount'], { price: { value: 5, currency: 'usd' } }, 0)
    expect(amount).toEqual({ value: 5, currency: 'USD' })
    expect(Object.getPrototypeOf(amount)).toBe(null)
    expect(Object.isFrozen(amount)).toBe(true)
  })

  test('takes an amount without a prototype', () => {
    const price = Object.assign(Object.create(null) as object, { value: 1.5, currency: 'EUR' })
    expect(slotValues(['price'], ['amount'], { price }, 0)).toEqual([
      { value: 1.5, currency: 'EUR' }
    ])
  })

  test.each<{ kind: string; value: unknown }>([
    { kind: 'a number', value: 5 },
    { kind: 'a string', value: '5 USD' },
    { kind: 'an array', value: [5, 'USD'] },
    {
      kind: 'an instance of a class',
      value: new (class Money {
        value = 5
        currency = 'USD'
      })()
    },
    { kind: 'a value that is not finite', value: { value: Number.NaN, currency: 'USD' } },
    { kind: 'a value that is a string', value: { value: '5', currency: 'USD' } },
    { kind: 'a currency of four letters', value: { value: 5, currency: 'EURO' } },
    { kind: 'a currency with a digit', value: { value: 5, currency: 'E1R' } },
    { kind: 'no currency', value: { value: 5 } },
    {
      kind: 'an inherited value',
      value: Object.assign(Object.create({ value: 5 }) as object, { currency: 'USD' })
    },
    {
      kind: 'a value behind a getter',
      value: {
        get value() {
          return 5
        },
        currency: 'USD'
      }
    },
    {
      kind: 'a revoked proxy',
      value: (() => {
        const { proxy, revoke } = Proxy.revocable({ value: 5, currency: 'USD' }, {})
        revoke()
        return proxy
      })()
    },
    {
      kind: 'a proxy whose prototype throws',
      value: new Proxy(
        { value: 5, currency: 'USD' },
        {
          getPrototypeOf() {
            throw new Error('no prototype')
          }
        }
      )
    },
    {
      kind: 'a proxy whose members throw',
      value: new Proxy(
        { value: 5, currency: 'USD' },
        {
          getOwnPropertyDescriptor() {
            throw new Error('no members')
          }
        }
      )
    }
  ])('marks $kind for an amount as a value of another kind', ({ value }) => {
    expect(slotValues(['price'], ['amount'], { price: value }, 0)).toEqual([null])
  })

  test('marks an amount for a name that takes a number as a value of another kind', () => {
    expect(slotValues(['count'], ['number'], { count: { value: 5, currency: 'USD' } }, 0)).toEqual([
      null
    ])
  })

  test('takes a Date as an instant, frozen and without a prototype', () => {
    const at = new Date(utc(2026, 12, 14, 3, 4, 5))
    const [value] = slotValues(['at'], ['date-time'], { at }, 0)
    expect(value).toEqual({ kind: 0, ms: at.getTime(), zone: undefined })
    expect(Object.getPrototypeOf(value)).toBe(null)
    expect(Object.isFrozen(value)).toBe(true)
  })

  test('reads a Date with the built-in it took when it loaded', () => {
    class Shifted extends Date {
      override getTime(): number {
        return 0
      }
    }
    const ms = utc(2026, 12, 14)
    expect(slotValues(['at'], ['date-time'], { at: new Shifted(ms) }, 0)).toEqual([
      { kind: 0, ms, zone: undefined }
    ])
  })

  test.each<{ kind: string; text: string; value: DateTimeValue }>([
    {
      kind: 'a date',
      text: '2026-12-14',
      value: { kind: 2, ms: utc(2026, 12, 14), zone: undefined }
    },
    {
      kind: 'a date and time',
      text: '2026-12-14T09:30:05',
      value: { kind: 1, ms: utc(2026, 12, 14, 9, 30, 5), zone: undefined }
    },
    {
      kind: 'fraction digits',
      text: '2026-12-14T09:30:05.25',
      value: { kind: 1, ms: utc(2026, 12, 14, 9, 30, 5, 250), zone: undefined }
    },
    {
      kind: 'Z',
      text: '2026-12-14T09:30:05Z',
      value: { kind: 0, ms: utc(2026, 12, 14, 9, 30, 5), zone: 'UTC' }
    },
    {
      kind: 'an offset',
      text: '2026-12-14T09:30:05+09:00',
      value: { kind: 0, ms: utc(2026, 12, 14, 0, 30, 5), zone: '+09:00' }
    },
    {
      kind: 'the offset of 14 hours',
      text: '2026-12-14T09:30:05-14:00',
      value: { kind: 0, ms: utc(2026, 12, 14, 23, 30, 5), zone: '-14:00' }
    },
    {
      kind: 'a leap day',
      text: '2024-02-29',
      value: { kind: 2, ms: utc(2024, 2, 29), zone: undefined }
    },
    {
      kind: 'the leap day of a century that is a multiple of 400',
      text: '2000-02-29',
      value: { kind: 2, ms: utc(2000, 2, 29), zone: undefined }
    },
    {
      kind: 'a year before 100',
      text: '0050-03-01',
      value: { kind: 2, ms: utc(50, 3, 1), zone: undefined }
    }
  ])('takes a string of $kind as MF2 writes it', ({ text, value }) => {
    expect(slotValues(['at'], ['date-time'], { at: text }, 0)).toEqual([value])
  })

  test.each<{ kind: string; text: string }>([
    { kind: 'a day the month does not have', text: '2026-02-29' },
    { kind: 'a leap day of a century not a multiple of 400', text: '1900-02-29' },
    { kind: 'the year 0', text: '0000-01-01' },
    { kind: 'the hour 24', text: '2026-12-14T24:00:00' },
    { kind: 'no seconds', text: '2026-12-14T09:30' },
    { kind: 'four fraction digits', text: '2026-12-14T09:30:05.1234' },
    { kind: 'a space for the T', text: '2026-12-14 09:30:05' },
    { kind: 'a lowercase z', text: '2026-12-14T09:30:05z' },
    { kind: 'an offset beyond 14 hours', text: '2026-12-14T09:30:05+14:30' },
    { kind: 'an offset without a colon', text: '2026-12-14T09:30:05+0900' },
    { kind: 'a time zone name', text: '2026-12-14T09:30:05[Asia/Tokyo]' },
    { kind: 'a time alone', text: '09:30:05' }
  ])('marks a string with $kind as a value of another kind', ({ text }) => {
    expect(slotValues(['at'], ['date-time'], { at: text }, 0)).toEqual([null])
  })

  test.each<{ kind: string; value: unknown }>([
    { kind: 'a number', value: 1797206400000 },
    { kind: 'an invalid Date', value: new Date(Number.NaN) },
    { kind: 'a plain object', value: { epochMilliseconds: 0 } },
    { kind: 'a boolean', value: true }
  ])('marks $kind for a date or a time as a value of another kind', ({ value }) => {
    expect(slotValues(['at'], ['date-time'], { at: value }, 0)).toEqual([null])
  })

  test('marks a Date for a name that takes text or a number as a value of another kind', () => {
    expect(slotValues(['name'], ['text-or-number'], { name: new Date(0) }, 0)).toEqual([null])
  })

  test.each<{ kind: string; value: unknown }>([
    { kind: 'undefined', value: undefined },
    { kind: 'null', value: null }
  ])('marks a name given $kind as given no value', ({ value }) => {
    expect(
      slotValues(['name', 'count'], ['text', 'number'], { name: value, count: value }, 0)
    ).toEqual([undefined, undefined])
  })

  test('never reads a value through a getter', () => {
    const getter = vi.fn<() => string>(() => 'x')
    const parameters = Object.defineProperty({}, 'name', { get: getter, enumerable: true })
    expect(() => slotValues(['name'], ['text'], parameters, 0)).toThrow('an accessor')
    expect(getter).not.toHaveBeenCalled()
  })

  test('checks numbers with the built-in it took when it loaded', () => {
    const original = Number.isFinite
    Number.isFinite = () => true
    try {
      expect(slotValues(['count'], ['number'], { count: Number.NaN }, 0)).toEqual([null])
    } finally {
      Number.isFinite = original
    }
  })
})

describe.runIf(typeof Temporal === 'object')("slotValues, with the engine's own Temporal", () => {
  test('takes each Temporal date and time type', () => {
    const names = ['instant', 'zoned', 'dateTime', 'date', 'time']
    expect(
      slotValues(
        names,
        names.map(() => 'date-time'),
        {
          instant: Temporal.Instant.fromEpochMilliseconds(utc(2026, 12, 14, 3, 4, 5)),
          zoned: Temporal.ZonedDateTime.from('2026-12-14T09:30:00+09:00[Asia/Tokyo]'),
          dateTime: Temporal.PlainDateTime.from('2026-12-14T09:30:05.25'),
          date: Temporal.PlainDate.from('2026-12-14'),
          time: Temporal.PlainTime.from('09:30:05.5')
        },
        0
      )
    ).toEqual([
      { kind: 0, ms: utc(2026, 12, 14, 3, 4, 5), zone: undefined },
      { kind: 0, ms: utc(2026, 12, 14, 0, 30), zone: 'Asia/Tokyo' },
      { kind: 1, ms: utc(2026, 12, 14, 9, 30, 5, 250), zone: undefined },
      { kind: 2, ms: utc(2026, 12, 14), zone: undefined },
      { kind: 3, ms: utc(1970, 1, 1, 9, 30, 5, 500), zone: undefined }
    ])
  })

  test("takes what the docs give for a Temporal library's values", () => {
    // The engine's own types write the same strings a library's do.
    const options = {
      calendarName: 'never',
      smallestUnit: 'millisecond',
      timeZoneName: 'never'
    } as const
    const zoned = Temporal.ZonedDateTime.from(
      '2026-12-14T09:30:00.123456+09:00[Asia/Tokyo][u-ca=japanese]'
    )
    const dateTime = Temporal.PlainDateTime.from('2026-12-14T09:30:05.25').withCalendar('hebrew')
    const date = Temporal.PlainDate.from('2026-12-14').withCalendar('hebrew')
    const instant = Temporal.Instant.fromEpochMilliseconds(utc(2026, 12, 14))
    const names = ['zoned', 'dateTime', 'date', 'instant']
    expect(
      slotValues(
        names,
        names.map(() => 'date-time'),
        {
          zoned: zoned.toString(options),
          dateTime: dateTime.toString(options),
          date: date.toString(options),
          instant: new Date(instant.epochMilliseconds)
        },
        0
      )
    ).toEqual([
      { kind: 0, ms: utc(2026, 12, 14, 0, 30, 0, 123), zone: '+09:00' },
      { kind: 1, ms: utc(2026, 12, 14, 9, 30, 5, 250), zone: undefined },
      { kind: 2, ms: utc(2026, 12, 14), zone: undefined },
      { kind: 0, ms: utc(2026, 12, 14), zone: undefined }
    ])
  })

  test('reads a date before the common era', () => {
    const date = Temporal.PlainDate.from('-000100-03-01')
    expect(slotValues(['at'], ['date-time'], { at: date }, 0)).toEqual([
      { kind: 2, ms: utc(-100, 3, 1), zone: undefined }
    ])
  })

  test('reads a date of another calendar by its ISO fields', () => {
    const date = Temporal.PlainDate.from('2026-12-14').withCalendar('hebrew')
    expect(slotValues(['at'], ['date-time'], { at: date }, 0)).toEqual([
      { kind: 2, ms: utc(2026, 12, 14), zone: undefined }
    ])
  })

  test.each<{ kind: string; value: () => unknown }>([
    { kind: 'a duration', value: () => Temporal.Duration.from({ hours: 1 }) },
    { kind: 'a year and month', value: () => Temporal.PlainYearMonth.from('2026-12') },
    { kind: 'a month and day', value: () => Temporal.PlainMonthDay.from('12-14') }
  ])('marks $kind as a value of another kind', ({ value }) => {
    expect(slotValues(['at'], ['date-time'], { at: value() }, 0)).toEqual([null])
  })

  test('reads Temporal values with the built-ins it took when it loaded', () => {
    const prototype = Temporal.Instant.prototype
    const descriptor = Object.getOwnPropertyDescriptor(prototype, 'epochMilliseconds')
    Object.defineProperty(prototype, 'epochMilliseconds', { get: () => 0, configurable: true })
    try {
      const at = Temporal.Instant.fromEpochMilliseconds(utc(2026, 12, 14))
      expect(slotValues(['at'], ['date-time'], { at }, 0)).toEqual([
        { kind: 0, ms: utc(2026, 12, 14), zone: undefined }
      ])
    } finally {
      Object.defineProperty(prototype, 'epochMilliseconds', descriptor as PropertyDescriptor)
    }
  })
})

describe.runIf(typeof Temporal === 'object')(
  'slotValues, with a Temporal type the engine made without the members the binding reads',
  () => {
    test("keeps reading the engine's other types", async () => {
      const native = Temporal
      // A bound function is native code without a prototype to read from.
      const ZonedDateTime = function () {}.bind(null)
      vi.stubGlobal('Temporal', {
        Instant: native.Instant,
        ZonedDateTime,
        PlainDateTime: native.PlainDateTime,
        PlainDate: native.PlainDate,
        PlainTime: native.PlainTime
      })
      vi.resetModules()
      try {
        const fresh = await import('../src/binding.ts')
        const instant = native.Instant.fromEpochMilliseconds(utc(2026, 12, 14))
        const zoned = native.ZonedDateTime.from('2026-12-14T09:30:00+09:00[Asia/Tokyo]')
        expect(
          fresh.slotValues(['at', 'in'], ['date-time', 'date-time'], { at: instant, in: zoned }, 0)
        ).toEqual([{ kind: 0, ms: utc(2026, 12, 14), zone: undefined }, null])
      } finally {
        vi.unstubAllGlobals()
        vi.resetModules()
      }
    })
  }
)

describe('slotValues, with a Temporal that throws as it is read', () => {
  test('loads and reads every other value', async () => {
    const descriptor = Object.getOwnPropertyDescriptor(globalThis, 'Temporal')
    Object.defineProperty(globalThis, 'Temporal', {
      configurable: true,
      get() {
        throw new Error('no Temporal')
      }
    })
    vi.resetModules()
    try {
      const fresh = await import('../src/binding.ts')
      expect(fresh.slotValues(['at'], ['date-time'], { at: new Date(0) }, 0)).toEqual([
        { kind: 0, ms: 0, zone: undefined }
      ])
    } finally {
      if (descriptor === undefined) {
        delete (globalThis as { Temporal?: unknown }).Temporal
      } else {
        Object.defineProperty(globalThis, 'Temporal', descriptor)
      }
      vi.resetModules()
    }
  })
})

describe('slotValues, with a Temporal whose source only names native code', () => {
  test('marks its values as values of another kind', async () => {
    const read = vi.fn<() => number>(() => 0)
    class Instant {
      static readonly note = '[native code]'
      get epochMilliseconds(): number {
        return read()
      }
    }
    vi.stubGlobal('Temporal', { Instant })
    vi.resetModules()
    try {
      const fresh = await import('../src/binding.ts')
      expect(fresh.slotValues(['at'], ['date-time'], { at: new Instant() }, 0)).toEqual([null])
      expect(read).not.toHaveBeenCalled()
    } finally {
      vi.unstubAllGlobals()
      vi.resetModules()
    }
  })
})

describe.runIf(typeof Temporal === 'object')(
  "slotValues, with a library's Temporal type that holds the engine's members",
  () => {
    test("leaves the engine's values of that type unread", async () => {
      const native = Temporal
      // The engine's own getter, on a type the engine did not make.
      class Instant {
        static readonly note = '[native code]'
      }
      Object.defineProperty(
        Instant.prototype,
        'epochMilliseconds',
        Object.getOwnPropertyDescriptor(
          native.Instant.prototype,
          'epochMilliseconds'
        ) as PropertyDescriptor
      )
      vi.stubGlobal('Temporal', { Instant })
      vi.resetModules()
      try {
        const fresh = await import('../src/binding.ts')
        const at = native.Instant.fromEpochMilliseconds(0)
        expect(fresh.slotValues(['at'], ['date-time'], { at }, 0)).toEqual([null])
      } finally {
        vi.unstubAllGlobals()
        vi.resetModules()
      }
    })
  }
)

describe.runIf(typeof Temporal === 'object')(
  'slotValues, with a native Temporal type whose method a library wrote',
  () => {
    test('marks its values as values of another kind without calling it', async () => {
      const native = Temporal
      const withCalendar = vi.fn<() => object>()
      // A bound function is native code; its getters here are the engine's
      // own, and its method is not.
      const PlainDate = function () {}.bind(null)
      const prototype = { withCalendar }
      for (const name of ['year', 'month', 'day']) {
        Object.defineProperty(
          prototype,
          name,
          Object.getOwnPropertyDescriptor(native.PlainDate.prototype, name) as PropertyDescriptor
        )
      }
      Object.defineProperty(PlainDate, 'prototype', { value: prototype })
      vi.stubGlobal('Temporal', { PlainDate })
      vi.resetModules()
      try {
        const fresh = await import('../src/binding.ts')
        const at = native.PlainDate.from('2026-12-14')
        expect(fresh.slotValues(['at'], ['date-time'], { at }, 0)).toEqual([null])
        expect(withCalendar).not.toHaveBeenCalled()
      } finally {
        vi.unstubAllGlobals()
        vi.resetModules()
      }
    })
  }
)

describe('slotValues, with a native Temporal type whose members a library wrote', () => {
  test('marks its values as values of another kind', async () => {
    const read = vi.fn<() => number>(() => 0)
    // A bound function is native code; its members here are not.
    const Instant = function () {}.bind(null)
    const prototype = {
      get epochMilliseconds(): number {
        return read()
      }
    }
    Object.defineProperty(Instant, 'prototype', { value: prototype })
    vi.stubGlobal('Temporal', { Instant })
    vi.resetModules()
    try {
      const fresh = await import('../src/binding.ts')
      const at = Object.create(prototype) as object
      expect(fresh.slotValues(['at'], ['date-time'], { at }, 0)).toEqual([null])
      expect(read).not.toHaveBeenCalled()
    } finally {
      vi.unstubAllGlobals()
      vi.resetModules()
    }
  })
})

describe('slotValues, with a Temporal a library installed', () => {
  test('marks its values as values of another kind', async () => {
    // A stand-in with every member the binding reads, so only the check that
    // the engine made it refuses it.
    class Instant {
      get epochMilliseconds(): number {
        return 0
      }
    }
    class ZonedDateTime {
      get epochMilliseconds(): number {
        return 0
      }
      get timeZoneId(): string {
        return 'UTC'
      }
    }
    class PlainDateTime {
      withCalendar(): this {
        return this
      }
      get year(): number {
        return 1970
      }
      get month(): number {
        return 1
      }
      get day(): number {
        return 1
      }
      get hour(): number {
        return 0
      }
      get minute(): number {
        return 0
      }
      get second(): number {
        return 0
      }
      get millisecond(): number {
        return 0
      }
    }
    class PlainDate {
      withCalendar(): this {
        return this
      }
      get year(): number {
        return 1970
      }
      get month(): number {
        return 1
      }
      get day(): number {
        return 1
      }
    }
    class PlainTime {
      get hour(): number {
        return 0
      }
      get minute(): number {
        return 0
      }
      get second(): number {
        return 0
      }
      get millisecond(): number {
        return 0
      }
    }
    vi.stubGlobal('Temporal', { Instant, ZonedDateTime, PlainDateTime, PlainDate, PlainTime })
    vi.resetModules()
    try {
      const fresh = await import('../src/binding.ts')
      expect(fresh.slotValues(['at'], ['date-time'], { at: new Instant() }, 0)).toEqual([null])
    } finally {
      vi.unstubAllGlobals()
      vi.resetModules()
    }
  })
})
