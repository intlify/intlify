import { describe, expect, test, vi } from 'vite-plus/test'

vi.mock('virtual:intlify/locales', () => ({
  locales: {
    en: () =>
      Promise.resolve({
        locale: 'en',
        parameters: [[], ['name']],
        messages: [() => 'Save', (slots: readonly string[]) => `Hello ⁨${slots[0]}⁩!`]
      }),
    ja: () =>
      Promise.resolve({
        locale: 'ja',
        parameters: [[], ['name']],
        messages: [() => '保存', (slots: readonly string[]) => `こんにちは、⁨${slots[0]}⁩！`]
      })
  }
}))

const { createLocalizer, IntlifyError, textSlots } = await import('../src/runtime.ts')

/** A module as the build integration lowers one. */
const lowered = {
  createApplication(binding: {
    format: (handle: object, use: number, parameters?: unknown) => string
    handles: readonly object[]
  }) {
    return {
      render(name: string) {
        return [
          binding.format(binding.handles[0], 0),
          binding.format(binding.handles[1], 1, { name })
        ]
      }
    }
  }
}

describe('createLocalizer', () => {
  test('binds one locale, and two localizers stay apart', async () => {
    const en = await createLocalizer({ locale: 'en' })
    const ja = await createLocalizer({ locale: 'ja' })
    const enApp = en.instantiate(lowered as never) as { render(name: string): string[] }
    const jaApp = ja.instantiate(lowered as never) as { render(name: string): string[] }
    expect(enApp.render('Ada')).toEqual(['Save', 'Hello ⁨Ada⁩!'])
    expect(jaApp.render('Ada')).toEqual(['保存', 'こんにちは、⁨Ada⁩！'])
    expect(enApp.render('Grace')).toEqual(['Save', 'Hello ⁨Grace⁩!'])
    expect(en.locale).toBe('en')
  })

  test('refuses a locale the build did not request, and a module it did not lower', async () => {
    await expect(createLocalizer({ locale: 'fr' })).rejects.toThrow(IntlifyError)
    const en = await createLocalizer({ locale: 'en' })
    expect(() => en.instantiate({ render() {} })).toThrow('was not lowered')
  })

  test("refuses another localizer's handles", async () => {
    let foreign: object | undefined
    const en = await createLocalizer({ locale: 'en' })
    const ja = await createLocalizer({ locale: 'ja' })
    en.instantiate({
      createApplication(binding: { handles: readonly object[] }) {
        foreign = binding.handles[0]
        return {}
      }
    } as never)
    expect(() =>
      ja.instantiate({
        createApplication(binding: { format: (handle: object, use: number) => string }) {
          return binding.format(foreign as object, 7)
        }
      } as never)
    ).toThrow("use 7: the handle is not one of this Localizer's")
  })
})

describe('textSlots', () => {
  test('gives the values in slot order', () => {
    expect(textSlots(['from', 'to'], { to: 'b', from: 'a' }, 0)).toEqual(['a', 'b'])
    expect(textSlots([], undefined, 0)).toEqual([])
    expect(textSlots([], {}, 0)).toEqual([])
    expect(textSlots(['name'], { name: '' }, 0)).toEqual([''])
    expect(textSlots(['name'], Object.assign(Object.create(null), { name: 'x' }), 0)).toEqual(['x'])
    expect(textSlots(['name'], { name: '😀' }, 0)).toEqual(['😀'])
  })

  test('refuses what is not exactly the named strings', () => {
    const cases: [readonly string[], unknown, string][] = [
      [['name'], undefined, 'the value of name is missing'],
      [['name'], null, 'not a plain object'],
      [['name'], ['x'], 'not a plain object'],
      [['name'], new Map(), 'not a plain object'],
      [['name'], {}, 'the value of name is missing'],
      [['name'], { name: 'x', extra: 'y' }, 'extra is not a parameter'],
      [['name'], { name: 1 }, 'the value of name is not a string'],
      [['name'], { name: new String('x') }, 'the value of name is not a string'],
      [['name'], { name: undefined }, 'the value of name is not a string'],
      [['name'], { name: '\ud800' }, 'unpaired surrogate'],
      [['name'], { name: '\udc00x' }, 'unpaired surrogate'],
      [['name'], { [Symbol('s')]: 'x', name: 'x' }, 'a symbol'],
      [
        ['name'],
        Object.defineProperty({}, 'name', { get: () => 'x', enumerable: true }),
        'an accessor'
      ]
    ]
    for (const [names, parameters, reason] of cases) {
      expect(() => textSlots(names, parameters, 3)).toThrow(reason)
    }
  })

  test('never reads a value through a getter', () => {
    const getter = vi.fn<() => string>(() => 'x')
    const parameters = Object.defineProperty({}, 'name', { get: getter, enumerable: true })
    expect(() => textSlots(['name'], parameters, 0)).toThrow('an accessor')
    expect(getter).not.toHaveBeenCalled()
  })
})
