import { describe, expect, test } from 'vite-plus/test'
import { page } from 'vite-plus/test/browser'

// The page is the example's index.html, which renders itself; an error it
// throws fails the run.

/** How Russian writes 1234 in this browser, which its locale data decides. */
const RU_1234 = new Intl.NumberFormat('ru').format(1234)

/** The text of each element, exactly, with the isolating controls around each value. */
const EN = {
  save: 'Save',
  heading: 'Welcome',
  first: 'Hello \u2068Ada\u2069!',
  second: 'Hello \u2068Ada\u2069!',
  brand: 'Intlify',
  inbox: '\u20683\u2069 messages',
  usage: '\u206812.3\u2069 MB used',
  'count-label': 'Message count'
}

/** The same elements in Japanese. */
const JA = {
  save: '保存',
  heading: 'ようこそ',
  first: 'こんにちは、\u2068Ada\u2069さん！',
  second: 'こんにちは、\u2068Ada\u2069さん！',
  brand: 'Intlify',
  inbox: '\u20683\u2069 件のメッセージ',
  usage: '\u206812.3\u2069 MB 使用中',
  'count-label': 'メッセージ数'
}

/** The same elements in Russian. */
const RU = {
  save: 'Сохранить',
  heading: 'Добро пожаловать',
  first: 'Привет, \u2068Ada\u2069!',
  second: 'Привет, \u2068Ada\u2069!',
  brand: 'Intlify',
  inbox: '\u20683\u2069 сообщения',
  usage: 'Использовано \u206812,3\u2069 МБ',
  'count-label': 'Количество сообщений'
}

function shown(): Record<string, string | null | undefined> {
  return Object.fromEntries(
    Object.keys(EN).map(id => [id, document.getElementById(id)?.textContent])
  )
}

function lang(): string {
  return document.documentElement.lang
}

/**
 * Enters `count` in the count input, as a visitor does.
 *
 * @param count - The count to enter.
 */
function enter(count: number): void {
  const input = document.querySelector<HTMLInputElement>('#count')!
  input.value = String(count)
  input.dispatchEvent(new Event('input'))
}

function inbox(): string | null | undefined {
  return document.getElementById('inbox')?.textContent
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

describe('the inbox shows the plural form its count needs', () => {
  test.each<{ locale: string; button: string; count: number; text: string }>([
    { locale: 'en', button: 'English', count: 0, text: 'No messages' },
    { locale: 'en', button: 'English', count: 1, text: '\u20681\u2069 message' },
    { locale: 'en', button: 'English', count: 21, text: '\u206821\u2069 messages' },
    { locale: 'en', button: 'English', count: 1234, text: '\u20681,234\u2069 messages' },
    { locale: 'ja', button: '日本語', count: 0, text: 'メッセージはありません' },
    { locale: 'ja', button: '日本語', count: 1, text: '\u20681\u2069 件のメッセージ' },
    { locale: 'ja', button: '日本語', count: 1234, text: '\u20681,234\u2069 件のメッセージ' },
    { locale: 'ru', button: 'Русский', count: 0, text: 'Нет сообщений' },
    { locale: 'ru', button: 'Русский', count: 1, text: '\u20681\u2069 сообщение' },
    { locale: 'ru', button: 'Русский', count: 3, text: '\u20683\u2069 сообщения' },
    { locale: 'ru', button: 'Русский', count: 5, text: '\u20685\u2069 сообщений' },
    { locale: 'ru', button: 'Русский', count: 21, text: '\u206821\u2069 сообщение' },
    { locale: 'ru', button: 'Русский', count: 1234, text: `\u2068${RU_1234}\u2069 сообщения` }
  ])('$count in $locale', async ({ locale, button, count, text }) => {
    await rendered()
    await switchTo(button, locale)
    enter(count)
    await expect.poll(inbox).toBe(text)
  })
})
