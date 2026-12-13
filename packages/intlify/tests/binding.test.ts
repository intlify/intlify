import { describe, expect, test, vi } from 'vite-plus/test'

import { bindingFor, IntlifyError, textSlots } from '../src/binding.ts'

import type { LocaleModule } from 'virtual:intlify/locales'

/** A locale's module: a message without parameters, and one with `name`. */
const module: LocaleModule = {
  locale: 'en',
  parameters: [[], ['name']],
  messages: [() => 'Save', (slots: readonly string[]) => `Hello ⁨${slots[0]}⁩!`]
}

describe('bindingFor', () => {
  test('gives one frozen handle for each message', () => {
    const { handles } = bindingFor(module)
    expect(handles).toHaveLength(2)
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

  test('refuses values that do not fit the message, naming the use', () => {
    const { format, handles } = bindingFor(module)
    expect(() => format(handles[1], 3, {})).toThrow(
      new IntlifyError('use 3: the value of name is missing')
    )
  })
})

describe('textSlots', () => {
  test.each<{ kind: string; names: readonly string[]; parameters: unknown; slots: string[] }>([
    {
      kind: 'the values in slot order',
      names: ['from', 'to'],
      parameters: { to: 'b', from: 'a' },
      slots: ['a', 'b']
    },
    { kind: 'no parameter object for no names', names: [], parameters: undefined, slots: [] },
    { kind: 'an empty object for no names', names: [], parameters: {}, slots: [] },
    { kind: 'an empty string', names: ['name'], parameters: { name: '' }, slots: [''] },
    {
      kind: 'an object without a prototype',
      names: ['name'],
      parameters: Object.assign(Object.create(null), { name: 'x' }),
      slots: ['x']
    },
    { kind: 'a paired surrogate', names: ['name'], parameters: { name: '😀' }, slots: ['😀'] }
  ])('accepts $kind', ({ names, parameters, slots }) => {
    expect(textSlots(names, parameters, 0)).toEqual(slots)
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
    { kind: 'a number', parameters: { name: 1 }, reason: 'the value of name is not a string' },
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
  ])('refuses $kind, naming the use', ({ parameters, reason }) => {
    expect(() => textSlots(['name'], parameters, 3)).toThrow(`use 3: `)
    expect(() => textSlots(['name'], parameters, 3)).toThrow(reason)
  })

  test('never reads a value through a getter', () => {
    const getter = vi.fn<() => string>(() => 'x')
    const parameters = Object.defineProperty({}, 'name', { get: getter, enumerable: true })
    expect(() => textSlots(['name'], parameters, 0)).toThrow('an accessor')
    expect(getter).not.toHaveBeenCalled()
  })
})
