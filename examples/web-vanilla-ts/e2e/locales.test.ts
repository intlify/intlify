import { expect, test } from 'vite-plus/test'
import { page } from 'vite-plus/test/browser'

// The page is the example's index.html, which renders itself; an error it
// throws fails the run.

/** The text of each element, exactly, with the isolating controls around each value. */
const EN = {
  save: 'Save',
  heading: 'Welcome',
  first: 'Hello \u2068Ada\u2069!',
  second: 'Hello \u2068Ada\u2069!',
  brand: 'Intlify'
}

/** The same elements in Japanese. */
const JA = {
  save: '保存',
  heading: 'ようこそ',
  first: 'こんにちは、\u2068Ada\u2069さん！',
  second: 'こんにちは、\u2068Ada\u2069さん！',
  brand: 'Intlify'
}

/** The same elements in Russian. */
const RU = {
  save: 'Сохранить',
  heading: 'Добро пожаловать',
  first: 'Привет, \u2068Ada\u2069!',
  second: 'Привет, \u2068Ada\u2069!',
  brand: 'Intlify'
}

function shown(): Record<string, string | null | undefined> {
  return Object.fromEntries(
    Object.keys(EN).map(id => [id, document.getElementById(id)?.textContent])
  )
}

function lang(): string {
  return document.documentElement.lang
}

/** Waits until the page has rendered itself. */
async function rendered(): Promise<void> {
  await expect.poll(() => document.getElementById('save')?.textContent).not.toBe('')
}

/**
 * Clicks a locale's button and waits until the page is in that locale.
 *
 * @param name - The button's name.
 * @param locale - The locale it selects.
 */
async function switchTo(name: string, locale: string): Promise<void> {
  await page.getByRole('button', { name }).click()
  await expect.poll(lang).toBe(locale)
}

test('the example page shows its text in en', async () => {
  await rendered()
  expect(shown()).toEqual(EN)
})

test('switching to ja renders the same elements in Japanese', async () => {
  await rendered()
  await switchTo('日本語', 'ja')
  expect(shown()).toEqual(JA)
})

test('switching to ru renders the same elements in Russian', async () => {
  await rendered()
  await switchTo('Русский', 'ru')
  expect(shown()).toEqual(RU)
})

test('switching back to en renders the English text again', async () => {
  await rendered()
  await switchTo('日本語', 'ja')
  await switchTo('English', 'en')
  expect(shown()).toEqual(EN)
})
