import { describe, expect, test, vi } from 'vite-plus/test'

vi.mock('virtual:intlify/locales', () => ({
  locales: {
    en: () =>
      Promise.resolve({
        locale: 'en',
        parameters: [[], ['name']],
        kinds: [[], ['text']],
        messages: [() => 'Save', (slots: readonly string[]) => `Hello ⁨${slots[0]}⁩!`]
      }),
    ja: () =>
      Promise.resolve({
        locale: 'ja',
        parameters: [[], ['name']],
        kinds: [[], ['text']],
        messages: [() => '保存', (slots: readonly string[]) => `こんにちは、⁨${slots[0]}⁩！`]
      })
  }
}))

const { createLocalizer, IntlifyError } = await import('../src/runtime.ts')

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
