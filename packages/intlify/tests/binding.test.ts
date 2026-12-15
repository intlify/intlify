import { describe, expect, test, vi } from 'vite-plus/test'

import { bindingFor, IntlifyError, slotValues } from '../src/binding.ts'

import type { ParameterKind } from '../src/binding.ts'

import type { LocaleModule } from 'virtual:intlify/locales'

/** A locale's module: a message without parameters, one with `name`, and one with `count`. */
const module: LocaleModule = {
  locale: 'en',
  parameters: [[], ['name'], ['count']],
  kinds: [[], ['text'], ['number']],
  messages: [
    () => 'Save',
    slots => `Hello ⁨${slots[0]}⁩!`,
    slots => `⁨${new Intl.NumberFormat('en').format(slots[0] as number)}⁩ messages`
  ]
}

describe('bindingFor', () => {
  test('gives one frozen handle for each message', () => {
    const { handles } = bindingFor(module)
    expect(handles).toHaveLength(3)
    expect(Object.isFrozen(handles)).toBe(true)
    expect(handles.every(handle => Object.isFrozen(handle))).toBe(true)
  })

  test('the binding is frozen', () => {
    expect(Object.isFrozen(bindingFor(module))).toBe(true)
  })

  test('formats a message without parameters', () => {
    const { format, handles } = bindingFor(module)
    expect(format(handles[0], 0)).toBe('Save')
  })

  test('formats a message with its values in slot order', () => {
    const { format, handles } = bindingFor(module)
    expect(format(handles[1], 0, { name: 'Ada' })).toBe('Hello ⁨Ada⁩!')
  })

  test("refuses another binding's handle, naming the use", () => {
    const { format } = bindingFor(module)
    const other = bindingFor(module)
    expect(() => format(other.handles[0], 7)).toThrow(
      new IntlifyError("use 7: the handle is not one of this Localizer's")
    )
  })

  test('formats a message with a number', () => {
    const { format, handles } = bindingFor(module)
    expect(format(handles[2], 0, { count: 1234 })).toBe('⁨1,234⁩ messages')
  })

  test('refuses a value of the wrong kind, naming the use', () => {
    const { format, handles } = bindingFor(module)
    expect(() => format(handles[2], 5, { count: '1234' })).toThrow(
      new IntlifyError('use 5: the value of count is not a finite number')
    )
  })

  test('refuses values that do not fit the message, naming the use', () => {
    const { format, handles } = bindingFor(module)
    expect(() => format(handles[1], 3, {})).toThrow(
      new IntlifyError('use 3: the value of name is missing')
    )
  })

  test('throws what a message records, naming the use and the parameter', () => {
    const refusing: LocaleModule = {
      ...module,
      messages: [
        ...module.messages.slice(0, 2),
        (_slots, context) => {
          context.fail('unsupported-operation', 0)
          return '{$count} messages'
        }
      ]
    }
    const { format, handles } = bindingFor(refusing)
    expect(() => format(handles[2], 4, { count: 1 })).toThrow(
      new IntlifyError('use 4: count could not be formatted (unsupported-operation)')
    )
  })
})

describe('slotValues', () => {
  test.each<{
    kind: string
    names: readonly string[]
    kinds: readonly ParameterKind[]
    parameters: unknown
    slots: (string | number)[]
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
      kind: 'a number',
      parameters: { name: 1 },
      reason:
        'the value of name is a number, but the message takes text; write {$name :number} in the message to pass a number'
    },
    {
      kind: 'a string object',
      parameters: { name: new String('x') },
      reason: 'the value of name is not a string'
    },
    {
      kind: 'an undefined value',
      parameters: { name: undefined },
      reason: 'the value of name is not a string'
    },
    { kind: 'a lone high surrogate', parameters: { name: '\ud800' }, reason: 'unpaired surrogate' },
    { kind: 'a lone low surrogate', parameters: { name: '\udc00x' }, reason: 'unpaired surrogate' },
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
  ])('refuses $kind for a text name, naming the use', ({ parameters, reason }) => {
    expect(() => slotValues(['name'], ['text'], parameters, 3)).toThrow(`use 3: `)
    expect(() => slotValues(['name'], ['text'], parameters, 3)).toThrow(reason)
  })

  test.each<{ kind: string; value: unknown }>([
    { kind: 'a numeric string', value: '3' },
    { kind: 'NaN', value: Number.NaN },
    { kind: 'an infinity', value: Number.POSITIVE_INFINITY },
    { kind: 'a negative infinity', value: Number.NEGATIVE_INFINITY },
    { kind: 'a bigint', value: 3n },
    { kind: 'a number object', value: new Number(3) },
    { kind: 'a boolean', value: true },
    { kind: 'null', value: null },
    { kind: 'an undefined value', value: undefined }
  ])('refuses $kind for a number name, naming the use', ({ value }) => {
    expect(() => slotValues(['count'], ['number'], { count: value }, 4)).toThrow(
      new IntlifyError('use 4: the value of count is not a finite number')
    )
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
      expect(() => slotValues(['count'], ['number'], { count: Number.NaN }, 0)).toThrow(
        'not a finite number'
      )
    } finally {
      Number.isFinite = original
    }
  })
})
