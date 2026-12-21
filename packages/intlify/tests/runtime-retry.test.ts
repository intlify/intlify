import { expect, test, vi } from 'vite-plus/test'

const attempts = vi.hoisted(() => ({ count: 0 }))

vi.mock('virtual:intlify/locales', () => ({
  errors: 'throw',
  release: null,
  locales: {
    en: () => {
      attempts.count += 1
      return attempts.count === 1
        ? Promise.reject(new Error('offline'))
        : Promise.resolve({ locale: 'en', parameters: [[]], kinds: [[]], messages: [() => 'Save'] })
    }
  }
}))

const { createLocalizer } = await import('../src/runtime.ts')

test('a failed load is not kept, and a later call loads again', async () => {
  await expect(createLocalizer({ locale: 'en' })).rejects.toThrow('offline')
  const en = await createLocalizer({ locale: 'en' })
  expect(en.locale).toBe('en')
  // A load that succeeded is kept.
  await createLocalizer({ locale: 'en' })
  expect(attempts.count).toBe(2)
})
