import { describe, expect, test, vi } from 'vite-plus/test'

import { bindingFor, IntlifyError, MessageError, slotValues } from '../src/binding.ts'

import type { FailurePolicy, FormatContext, ParameterKind, SlotValue } from '../src/binding.ts'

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
    return new Intl.NumberFormat('en', { style: 'currency', currency: value.currency }).format(
      value.value
    )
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
    const { handles } = bindingFor(module, strict)
    expect(handles).toHaveLength(4)
    expect(Object.isFrozen(handles)).toBe(true)
    expect(handles.every(handle => Object.isFrozen(handle))).toBe(true)
  })

  test('the binding is frozen', () => {
    expect(Object.isFrozen(bindingFor(module, strict))).toBe(true)
  })

  test('formats a message without parameters', () => {
    const { format, handles } = bindingFor(module, strict)
    expect(format(handles[0], 0)).toBe('Save')
  })

  test('formats a message with its values in slot order', () => {
    const { format, handles } = bindingFor(module, strict)
    expect(format(handles[1], 0, { name: 'Ada' })).toBe('Hello ⁨Ada⁩!')
  })

  test("refuses another binding's handle, naming the use", () => {
    const { format } = bindingFor(module, strict)
    const other = bindingFor(module, strict)
    expect(() => format(other.handles[0], 7)).toThrow(
      new IntlifyError("use 7: the handle is not one of this Localizer's")
    )
  })

  test('formats a message with a number', () => {
    const { format, handles } = bindingFor(module, strict)
    expect(format(handles[2], 0, { count: 1234 })).toBe('⁨1,234⁩ messages')
  })
})

describe('bindingFor, when a value fails', () => {
  test('throws the failure under the strict entry, naming the use, the type and the parameter', () => {
    const { format, handles } = bindingFor(module, strict)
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
    const { format, handles } = bindingFor(module, policy)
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
    const { format, handles } = bindingFor(twice, strict)
    expect(() => format(handles[3], 6, { count: undefined, name: 3 })).toThrow(
      'use 6: the value of count is undefined or null (unresolved-variable)'
    )
  })

  test.each<{ kind: string; value: unknown }>([
    { kind: 'undefined', value: undefined },
    { kind: 'null', value: null }
  ])('takes a name given $kind as an unresolved variable', ({ value }) => {
    const { policy, errors } = reporting()
    const { format, handles } = bindingFor(module, policy)
    expect(format(handles[1], 0, { name: value })).toBe('Hello ⁨{$name}⁩!')
    expect(errors.map(error => [error.type, error.message])).toEqual([
      ['unresolved-variable', 'use 0: the value of name is undefined or null (unresolved-variable)']
    ])
    const thrown = bindingFor(module, strict)
    expect(() => thrown.format(thrown.handles[1], 0, { name: value })).toThrow(MessageError)
  })

  test('fails neither entry for a value the message does not read', () => {
    const { policy, errors } = reporting()
    const reported = bindingFor(module, policy)
    expect(reported.format(reported.handles[3], 0, { count: undefined, name: 'Ada' })).toBe(
      '⁨Ada⁩ and ⁨Ada⁩'
    )
    expect(errors).toEqual([])
    const thrown = bindingFor(module, strict)
    expect(thrown.format(thrown.handles[3], 0, { count: 'x', name: 'Ada' })).toBe('⁨Ada⁩ and ⁨Ada⁩')
  })

  test('never holds the value', () => {
    const { policy, errors } = reporting()
    const { format, handles } = bindingFor(module, policy)
    format(handles[2], 0, { count: 'secret' })
    expect(errors).toHaveLength(1)
    expect(JSON.stringify(errors[0])).not.toContain('secret')
    expect(errors[0].message).not.toContain('secret')
    expect(Object.values(errors[0])).not.toContain('secret')
  })

  test('reports after the text is established, so a handler may format again', () => {
    const seen: string[] = []
    let format: (handle: object, use: number, parameters?: unknown) => string = () => ''
    const binding = bindingFor(module, {
      errors: 'report',
      onError: error => seen.push(`${error.type}: ${format(binding.handles[0], 9)}`)
    })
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
    const thrown = bindingFor(refusing, strict)
    expect(() => thrown.format(thrown.handles[2], 4, { count: 1 })).toThrow(MessageError)
    const { policy, errors } = reporting()
    const { format, handles } = bindingFor(refusing, policy)
    expect(format(handles[2], 4, { count: 1 })).toBe('⁨{$count}⁩ messages')
    expect(errors.map(error => error.message)).toEqual([
      'use 4: this platform cannot format count as the message asks (unsupported-operation)'
    ])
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
    const { format, handles } = bindingFor(literal, policy)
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
      const { format, handles } = bindingFor(module, policy)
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
