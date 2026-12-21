import { beforeEach, describe, expect, test, vi } from 'vite-plus/test'

// How many times each locale's module was loaded, and whether ru's next
// load fails.
const state = vi.hoisted(() => ({ loads: { en: 0, ja: 0, ru: 0 }, failRu: false }))

/**
 * A locale's module with one message.
 *
 * @param locale - The locale.
 * @param text - The message's text.
 * @returns The module.
 */
function module(locale: string, text: string) {
  return { locale, parameters: [[]], kinds: [[]], messages: [() => text] }
}

vi.mock('virtual:intlify/locales', () => ({
  errors: 'throw',
  release: null,
  locales: {
    en: () => {
      state.loads.en += 1
      return Promise.resolve(module('en', 'Save'))
    },
    ja: () => {
      state.loads.ja += 1
      return Promise.resolve(module('ja', '保存'))
    },
    ru: () => {
      state.loads.ru += 1
      return state.failRu
        ? Promise.reject(new Error('offline'))
        : Promise.resolve(module('ru', 'Сохранить'))
    }
  }
}))

/** A module as the build integration lowers one. */
const lowered = {
  createApplication(binding: {
    format: (handle: object, use: number) => string
    handles: readonly object[]
  }) {
    return { save: () => binding.format(binding.handles[0], 0) }
  }
}

/**
 * The runtime, evaluated anew, so that it has loaded nothing.
 *
 * @returns The runtime module.
 */
async function freshRuntime() {
  vi.resetModules()
  return await import('../src/runtime.ts')
}

beforeEach(() => {
  state.loads = { en: 0, ja: 0, ru: 0 }
  state.failRu = false
})

describe('createLocalizer, loading', () => {
  test('loads the module of the locale it binds and no other', async () => {
    const { createLocalizer } = await freshRuntime()
    const en = await createLocalizer({ locale: 'en' })
    expect((en.instantiate(lowered as never) as { save(): string }).save()).toBe('Save')
    expect(state.loads).toEqual({ en: 1, ja: 0, ru: 0 })
  })

  test('loads a locale once, for the first Localizer that binds it', async () => {
    const { createLocalizer } = await freshRuntime()
    await createLocalizer({ locale: 'en' })
    const ja = await createLocalizer({ locale: 'ja' })
    await createLocalizer({ locale: 'ja' })
    await createLocalizer({ locale: 'en' })
    expect((ja.instantiate(lowered as never) as { save(): string }).save()).toBe('保存')
    expect(state.loads).toEqual({ en: 1, ja: 1, ru: 0 })
  })

  test('shares one load between Localizers created together', async () => {
    const { createLocalizer } = await freshRuntime()
    const [first, second] = await Promise.all([
      createLocalizer({ locale: 'ja' }),
      createLocalizer({ locale: 'ja' })
    ])
    expect([first.locale, second.locale]).toEqual(['ja', 'ja'])
    expect(state.loads).toEqual({ en: 0, ja: 1, ru: 0 })
  })

  test('refuses a locale the build did not request, loading nothing', async () => {
    const { createLocalizer, IntlifyError } = await freshRuntime()
    const refused = createLocalizer({ locale: 'fr' })
    await expect(refused).rejects.toThrow(IntlifyError)
    await expect(refused).rejects.toThrow('the locale "fr" was not built; built: en, ja, ru')
    expect(state.loads).toEqual({ en: 0, ja: 0, ru: 0 })
  })

  test('refuses a name that only the prototype of an object has', async () => {
    const { createLocalizer } = await freshRuntime()
    for (const locale of ['constructor', '__proto__', 'toString', 'hasOwnProperty']) {
      await expect(createLocalizer({ locale })).rejects.toThrow(
        `the locale ${JSON.stringify(locale)} was not built`
      )
    }
    expect(state.loads).toEqual({ en: 0, ja: 0, ru: 0 })
  })

  test('refuses a locale that is not a string, even one that names a locale as a key', async () => {
    const { createLocalizer } = await freshRuntime()
    await expect(createLocalizer({ locale: ['en'] as never })).rejects.toThrow('was not built')
    await expect(createLocalizer({ locale: 1 as never })).rejects.toThrow('was not built')
    expect(state.loads).toEqual({ en: 0, ja: 0, ru: 0 })
  })

  test("keeps a locale's failed load from the others, and loads it again later", async () => {
    const { createLocalizer } = await freshRuntime()
    state.failRu = true
    await expect(createLocalizer({ locale: 'ru' })).rejects.toThrow('offline')
    const en = await createLocalizer({ locale: 'en' })
    state.failRu = false
    const ru = await createLocalizer({ locale: 'ru' })
    expect([en.locale, ru.locale]).toEqual(['en', 'ru'])
    expect(state.loads).toEqual({ en: 1, ja: 0, ru: 2 })
  })
})
