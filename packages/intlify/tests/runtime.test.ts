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
  release: null,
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
    __intlifyFactory(binding: {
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
  __intlifyFactory(binding: {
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

  test('gives a module without a factory its own exports', async () => {
    const en = await createLocalizer({ locale: 'en' })
    const helpers = { LIMIT: 99, clamp: (n: number) => Math.min(n, 99) }
    const instance = en.instantiate(helpers)
    expect(instance.LIMIT).toBe(99)
    expect(instance.clamp(120)).toBe(99)
  })

  test('calls none of the functions of a module without a factory', async () => {
    const en = await createLocalizer({ locale: 'en' })
    const createApplication = vi.fn(() => 'made')
    const instance = en.instantiate({ createApplication })
    expect(createApplication).not.toHaveBeenCalled()
    expect(instance.createApplication()).toBe('made')
  })

  test('refuses what is not a module namespace', async () => {
    const en = await createLocalizer({ locale: 'en' })
    expect(() => en.instantiate(undefined as never)).toThrow(IntlifyError)
  })

  test('refuses null, which is no module namespace either', async () => {
    const en = await createLocalizer({ locale: 'en' })
    expect(() => en.instantiate(null as never)).toThrow(IntlifyError)
  })

  test("refuses another localizer's handles", async () => {
    let foreign: object | undefined
    const en = await createLocalizer({ locale: 'en' })
    const ja = await createLocalizer({ locale: 'ja' })
    en.instantiate({
      __intlifyFactory(binding: { handles: readonly object[] }) {
        foreign = binding.handles[0]
        return {}
      }
    } as never)
    expect(() =>
      ja.instantiate({
        __intlifyFactory(binding: { format: (handle: object, use: number) => string }) {
          return binding.format(foreign as object, 7)
        }
      } as never)
    ).toThrow("use 7: the handle is not one of this Localizer's")
  })
})

/** A module as the build integration lowers one, which shows the time zone its messages read. */
const zoned = {
  __intlifyFactory(binding: {
    format: (handle: object, use: number, parameters?: unknown) => string
    handles: readonly object[]
  }) {
    return { zone: binding.format(binding.handles[2], 2) }
  }
}

/**
 * The time zone `zoned` formats for a Localizer.
 *
 * @param localizer - The Localizer.
 * @returns The time zone.
 */
function zoneOf(localizer: { instantiate<T extends object>(application: T): T }): string {
  return (localizer.instantiate(zoned as never) as { zone: string }).zone
}

describe('createLocalizer, its time zone', () => {
  test('binds the time zone it is given, as Intl writes it', async () => {
    const en = await createLocalizer({ locale: 'en', timeZone: 'asia/tokyo' })
    expect(en.timeZone).toBe('Asia/Tokyo')
    expect(zoneOf(en)).toBe('Asia/Tokyo')
  })

  test('binds an offset', async () => {
    const en = await createLocalizer({ locale: 'en', timeZone: '+09:00' })
    expect(zoneOf(en)).toBe('+09:00')
  })

  test("binds the executing environment's time zone without one", async () => {
    const en = await createLocalizer({ locale: 'en' })
    expect(en.timeZone).toBe(new Intl.DateTimeFormat().resolvedOptions().timeZone)
  })

  test('keeps two localizers of one locale in their own time zones', async () => {
    const tokyo = await createLocalizer({ locale: 'en', timeZone: 'Asia/Tokyo' })
    const paris = await createLocalizer({ locale: 'en', timeZone: 'Europe/Paris' })
    expect([zoneOf(tokyo), zoneOf(paris)]).toEqual(['Asia/Tokyo', 'Europe/Paris'])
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
      release: null,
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
        __intlifyFactory: (binding: {
          format: (handle: object, use: number, parameters?: unknown) => string
          handles: readonly object[]
        }) => ({ text: binding.format(binding.handles[0], 16, { name: undefined }) })
      } as never) as { text: string }
      expect(app.text).toBe('Hi ⁨{$name}⁩')
      expect(onError).toHaveBeenCalledOnce()
      // An application's choice still wins.
      const strict = await built.createLocalizer({ locale: 'en', errors: 'throw' })
      expect(() =>
        strict.instantiate({
          __intlifyFactory: (binding: {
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

describe('createLocalizer, instances', () => {
  test('keeps one instance for each module and Localizer', async () => {
    const en = await createLocalizer({ locale: 'en' })
    const ja = await createLocalizer({ locale: 'ja' })
    let made = 0
    const module = {
      __intlifyFactory(binding: {
        format: (handle: object, use: number) => string
        handles: readonly object[]
      }) {
        made += 1
        return { save: () => binding.format(binding.handles[0], 0) }
      }
    }
    const first = en.instantiate(module as never) as { save(): string }
    expect(en.instantiate(module as never)).toBe(first)
    const other = ja.instantiate(module as never) as { save(): string }
    expect(other).not.toBe(first)
    expect([first.save(), other.save()]).toEqual(['Save', '保存'])
    expect(made).toBe(2)
  })

  test('calls the factory as a plain function', async () => {
    const en = await createLocalizer({ locale: 'en' })
    const receivers: unknown[] = []
    en.instantiate({
      __intlifyFactory(this: unknown) {
        receivers.push(this)
        return {}
      }
    } as never)
    expect(receivers).toEqual([undefined])
  })

  test("gives an instance the module's own exports beside those its factory returns", async () => {
    const en = await createLocalizer({ locale: 'en' })
    const module = {
      LIMIT: 99,
      __intlifyFactory(binding: {
        format: (handle: object, use: number) => string
        handles: readonly object[]
      }) {
        return {
          save: () => binding.format(binding.handles[0], 0),
          get later() {
            return 'read when asked'
          }
        }
      }
    }
    const instance = en.instantiate(module as never) as Record<string, unknown>
    expect(Object.keys(instance).toSorted()).toEqual(['LIMIT', 'later', 'save'])
    expect(instance.LIMIT).toBe(99)
    expect(instance.later).toBe('read when asked')
    expect(Object.isFrozen(instance)).toBe(true)
  })

  test('gives what the factory returns in place of what the module holds by that name', async () => {
    const en = await createLocalizer({ locale: 'en' })
    // `export *` gives the module another `label`, which its own hid.
    const module = {
      label: () => 0,
      __intlifyFactory: () => ({ label: () => 'Inbox' })
    }
    const instance = en.instantiate(module as never) as unknown as { label(): string }
    expect(Object.keys(instance)).toEqual(['label'])
    expect(instance.label()).toBe('Inbox')
    expect(Object.isFrozen(instance)).toBe(true)
  })

  test("reads the module's own exports when they are read", async () => {
    const en = await createLocalizer({ locale: 'en' })
    const module: Record<string, unknown> = { count: 1 }
    const instance = en.instantiate(module as never) as { count: number }
    module.count = 2
    expect(instance.count).toBe(2)
  })

  test('keeps a getter the factory returns, which reads when it is read', async () => {
    const en = await createLocalizer({ locale: 'en' })
    let current = 'first'
    const instance = en.instantiate({
      __intlifyFactory() {
        return {
          get later() {
            return current
          }
        }
      }
    } as never) as { later: string }
    current = 'second'
    expect(instance.later).toBe('second')
  })

  test('refuses a unit of a production build in a development build', async () => {
    const en = await createLocalizer({ locale: 'en' })
    const released = {
      __intlifyFactory(binding: { admit: (identity: string, unit: string) => void }) {
        binding.admit('sha256:a', 'src/app.ts')
        return {}
      }
    }
    expect(() => en.instantiate(released as never)).toThrow(
      'the module src/app.ts is from another build: it carries sha256:a, and this build none; serve every file from one build'
    )
  })

  test('gives the factory a binding it cannot change', async () => {
    const en = await createLocalizer({ locale: 'en' })
    let given: object | undefined
    en.instantiate({
      __intlifyFactory(binding: object) {
        given = binding
        return {}
      }
    } as never)
    expect(Object.isFrozen(given)).toBe(true)
  })

  test("reads another module's instance for the same Localizer through the binding", async () => {
    const en = await createLocalizer({ locale: 'en' })
    const ja = await createLocalizer({ locale: 'ja' })
    type Binding = {
      format: (handle: object, use: number) => string
      handles: readonly object[]
      instanceOf: (namespace: object) => Record<string, () => string>
    }
    const inbox = {
      __intlifyFactory(binding: Binding) {
        return { save: () => binding.format(binding.handles[0], 0) }
      }
    }
    const app = {
      __intlifyFactory(binding: Binding) {
        return { render: () => binding.instanceOf(inbox).save() }
      }
    }
    const enApp = en.instantiate(app as never) as { render(): string }
    const jaApp = ja.instantiate(app as never) as { render(): string }
    expect([enApp.render(), jaApp.render()]).toEqual(['Save', '保存'])
    expect(en.instantiate(inbox as never)).not.toBe(ja.instantiate(inbox as never))
  })

  test('finds the instance being made when modules lead back to each other', async () => {
    const en = await createLocalizer({ locale: 'en' })
    type Binding = { instanceOf: (namespace: object) => object }
    const a: Record<string, unknown> = {}
    const b = {
      __intlifyFactory(binding: Binding) {
        return { a: binding.instanceOf(a) }
      }
    }
    a.__intlifyFactory = (binding: Binding) => ({ b: binding.instanceOf(b) })
    const instance = en.instantiate(a as never) as { b: { a: unknown } }
    expect(instance.b.a).toBe(instance)
  })
})
