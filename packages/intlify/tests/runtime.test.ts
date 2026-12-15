import { describe, expect, test, vi } from 'vite-plus/test'

type Context = { fail: (type: string, slot: number) => void; timeZone: string }

/**
 * The name as a generated message inserts it, or its fallback value after recording why.
 *
 * @param value - The call's value of `name`, as the binding gives it.
 * @param context - The call's format context.
 * @returns The text the placeholder shows.
 */
function name(value: string | null | undefined, context: Context): string {
  if (typeof value === 'string') {
    return value
  }
  context.fail(value === undefined ? 'unresolved-variable' : 'bad-operand', 0)
  return '{$name}'
}

vi.mock('virtual:intlify/locales', () => ({
  // As the development server's build decides.
  errors: 'throw',
  locales: {
    en: () =>
      Promise.resolve({
        locale: 'en',
        parameters: [[], ['name'], []],
        kinds: [[], ['text'], []],
        messages: [
          () => 'Save',
          (slots: readonly (string | null | undefined)[], context: Context) =>
            `Hello ⁨${name(slots[0], context)}⁩!`,
          // What a date and time expression reads of its format context.
          (_slots: readonly never[], context: Context) => context.timeZone
        ]
      }),
    ja: () =>
      Promise.resolve({
        locale: 'ja',
        parameters: [[], ['name'], []],
        kinds: [[], ['text'], []],
        messages: [
          () => '保存',
          (slots: readonly (string | null | undefined)[], context: Context) =>
            `こんにちは、⁨${name(slots[0], context)}⁩！`,
          (_slots: readonly never[], context: Context) => context.timeZone
        ]
      })
  }
}))

const { createLocalizer, IntlifyError, MessageError } = await import('../src/runtime.ts')

/**
 * A lowered module whose `greet` formats the greeting at use `use`.
 *
 * @param use - The use's number.
 * @returns The lowered module.
 */
function greeting(use: number) {
  return {
    createApplication(binding: {
      format: (handle: object, use: number, parameters?: unknown) => string
      handles: readonly object[]
    }) {
      return {
        greet: (value: unknown) => binding.format(binding.handles[1], use, { name: value })
      }
    }
  }
}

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

  test('refuses a locale the build did not request', async () => {
    await expect(createLocalizer({ locale: 'fr' })).rejects.toThrow(IntlifyError)
  })

  test('refuses a module the build integration did not lower', async () => {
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

/** A module as the build integration lowers one, which shows the time zone its messages read. */
const zoned = {
  createApplication(binding: {
    format: (handle: object, use: number, parameters?: unknown) => string
    handles: readonly object[]
  }) {
    return binding.format(binding.handles[2], 2)
  }
}

describe('createLocalizer, its time zone', () => {
  test('binds the time zone it is given, as Intl writes it', async () => {
    const en = await createLocalizer({ locale: 'en', timeZone: 'asia/tokyo' })
    expect(en.timeZone).toBe('Asia/Tokyo')
    expect(en.instantiate(zoned as never)).toBe('Asia/Tokyo')
  })

  test('binds an offset', async () => {
    const en = await createLocalizer({ locale: 'en', timeZone: '+09:00' })
    expect(en.instantiate(zoned as never)).toBe('+09:00')
  })

  test("binds the executing environment's time zone without one", async () => {
    const en = await createLocalizer({ locale: 'en' })
    expect(en.timeZone).toBe(new Intl.DateTimeFormat().resolvedOptions().timeZone)
  })

  test('keeps two localizers of one locale in their own time zones', async () => {
    const tokyo = await createLocalizer({ locale: 'en', timeZone: 'Asia/Tokyo' })
    const paris = await createLocalizer({ locale: 'en', timeZone: 'Europe/Paris' })
    expect([tokyo.instantiate(zoned as never), paris.instantiate(zoned as never)]).toEqual([
      'Asia/Tokyo',
      'Europe/Paris'
    ])
  })

  test('refuses a time zone Intl does not accept, and one that is not a string', async () => {
    await expect(createLocalizer({ locale: 'en', timeZone: 'Mars/Olympus' })).rejects.toThrow(
      new IntlifyError('the time zone "Mars/Olympus" is not one Intl accepts')
    )
    await expect(createLocalizer({ locale: 'en', timeZone: 9 as never })).rejects.toThrow(
      new IntlifyError('timeZone is not a string')
    )
  })
})

describe('createLocalizer, when a value fails', () => {
  test('throws the failure where the build says so', async () => {
    const en = await createLocalizer({ locale: 'en' })
    const app = en.instantiate(greeting(11) as never) as { greet(value: unknown): string }
    expect(() => app.greet(undefined)).toThrow(MessageError)
    expect(() => app.greet(undefined)).toThrow(
      'use 11: the value of name is undefined or null (unresolved-variable)'
    )
  })

  test('returns the fallback value and gives the failure to onError when it reports', async () => {
    const errors: { type: string; parameter: string; locale: string; use: number }[] = []
    const ja = await createLocalizer({
      locale: 'ja',
      errors: 'report',
      onError: ({ type, parameter, locale, use }) => errors.push({ type, parameter, locale, use })
    })
    const app = ja.instantiate(greeting(12) as never) as { greet(value: unknown): string }
    expect(app.greet(null)).toBe('こんにちは、⁨{$name}⁩！')
    expect(app.greet(3)).toBe('こんにちは、⁨{$name}⁩！')
    expect(errors).toEqual([
      { type: 'unresolved-variable', parameter: 'name', locale: 'ja', use: 12 },
      { type: 'bad-operand', parameter: 'name', locale: 'ja', use: 12 }
    ])
  })

  test('still throws when only a handler is given', async () => {
    const onError = vi.fn<(error: unknown) => void>()
    const en = await createLocalizer({ locale: 'en', onError })
    const app = en.instantiate(greeting(13) as never) as { greet(value: unknown): string }
    expect(() => app.greet(undefined)).toThrow(MessageError)
    expect(onError).not.toHaveBeenCalled()
  })

  test('writes each distinct failure to the console once without a handler', async () => {
    const written = vi.spyOn(console, 'error').mockImplementation(() => undefined)
    try {
      const en = await createLocalizer({ locale: 'en', errors: 'report' })
      const first = en.instantiate(greeting(14) as never) as { greet(value: unknown): string }
      const second = en.instantiate(greeting(15) as never) as { greet(value: unknown): string }
      expect(first.greet(undefined)).toBe('Hello ⁨{$name}⁩!')
      first.greet(undefined)
      // Another Localizer of the same locale shares what was written.
      const again = await createLocalizer({ locale: 'en', errors: 'report' })
      ;(again.instantiate(greeting(14) as never) as { greet(value: unknown): string }).greet(null)
      second.greet(undefined)
      first.greet(1)
      expect(written.mock.calls.map(([error]) => [error.use, error.type])).toEqual([
        [14, 'unresolved-variable'],
        [15, 'unresolved-variable'],
        [14, 'bad-operand']
      ])
    } finally {
      written.mockRestore()
    }
  })

  test('reports the failure where the build says so', async () => {
    vi.resetModules()
    vi.doMock('virtual:intlify/locales', () => ({
      errors: 'report',
      locales: {
        en: () =>
          Promise.resolve({
            locale: 'en',
            parameters: [['name']],
            kinds: [['text']],
            messages: [
              (slots: readonly (string | null | undefined)[], context: Context) =>
                `Hi ⁨${name(slots[0], context)}⁩`
            ]
          })
      }
    }))
    try {
      const built = await import('../src/runtime.ts')
      const onError = vi.fn<(error: unknown) => void>()
      const en = await built.createLocalizer({ locale: 'en', onError })
      const app = en.instantiate({
        createApplication: (binding: {
          format: (handle: object, use: number, parameters?: unknown) => string
          handles: readonly object[]
        }) => binding.format(binding.handles[0], 16, { name: undefined })
      } as never)
      expect(app).toBe('Hi ⁨{$name}⁩')
      expect(onError).toHaveBeenCalledOnce()
      // An application's choice still wins.
      const strict = await built.createLocalizer({ locale: 'en', errors: 'throw' })
      expect(() =>
        strict.instantiate({
          createApplication: (binding: {
            format: (handle: object, use: number, parameters?: unknown) => string
            handles: readonly object[]
          }) => binding.format(binding.handles[0], 16, { name: undefined })
        } as never)
      ).toThrow(built.MessageError)
    } finally {
      vi.doUnmock('virtual:intlify/locales')
      vi.resetModules()
    }
  })

  test('refuses an unknown way to treat failures and a handler that is not a function', async () => {
    await expect(createLocalizer({ locale: 'en', errors: 'log' as never })).rejects.toThrow(
      new IntlifyError(`errors is "log"; it takes 'throw' or 'report'`)
    )
    await expect(createLocalizer({ locale: 'en', onError: 'log' as never })).rejects.toThrow(
      new IntlifyError('onError is not a function')
    )
  })
})
