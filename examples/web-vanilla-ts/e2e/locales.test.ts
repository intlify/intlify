import { describe, expect, test } from 'vite-plus/test'
import { page } from 'vite-plus/test/browser'

// The page is the example's index.html, which renders itself; an error it
// throws fails the run.

/** How Russian writes 1234 in this browser, which its locale data decides. */
const RU_1234 = new Intl.NumberFormat('ru').format(1234)

/** What the page passes as the server's text while it saves, shown as it is. */
const DETAIL = 'PUT /drafts/3 (2 of 3)'

/** The text of each element, exactly, with the isolating controls around each value. */
const EN = {
  save: 'Save',
  heading: 'Welcome',
  first: 'Hello \u2068Ada\u2069!',
  second: 'Hello \u2068Ada\u2069!',
  brand: 'Intlify',
  inbox: '\u20683\u2069 messages',
  usage: '\u206812.3\u2069 MB used',
  'count-label': 'Message count',
  'pending-label': 'Saving changes',
  badge: 'Ready',
  status: 'All changes saved',
  hint: '',
  note: 'Done'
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
  'count-label': 'メッセージ数',
  'pending-label': '変更を保存中',
  badge: '準備完了',
  status: 'すべての変更を保存しました',
  hint: '',
  note: '完了'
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
  'count-label': 'Количество сообщений',
  'pending-label': 'Сохранение изменений',
  badge: 'Готово',
  status: 'Все изменения сохранены',
  hint: '',
  note: 'Выполнено'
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

/**
 * Checks or clears the box that says changes are being saved, as a visitor
 * does.
 *
 * @param checked - Whether changes are being saved.
 */
function setPending(checked: boolean): void {
  const input = document.querySelector<HTMLInputElement>('#pending')!
  input.checked = checked
  input.dispatchEvent(new Event('change'))
}

/**
 * The text of each element that shows the save state.
 *
 * @returns Each element's text, by its id.
 */
function saveState(): Record<string, string | null | undefined> {
  return Object.fromEntries(
    ['badge', 'status', 'hint', 'note'].map(id => [id, document.getElementById(id)?.textContent])
  )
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

describe('each element chooses its text by the save state', () => {
  test.each<{ locale: string; button: string; pending: boolean; texts: Record<string, string> }>([
    {
      locale: 'en',
      button: 'English',
      pending: true,
      texts: { badge: 'Busy', status: 'Syncing…', hint: 'Please wait', note: DETAIL }
    },
    {
      locale: 'en',
      button: 'English',
      pending: false,
      texts: { badge: 'Ready', status: 'All changes saved', hint: '', note: 'Done' }
    },
    {
      locale: 'ja',
      button: '日本語',
      pending: true,
      texts: { badge: '処理中', status: '同期中…', hint: 'お待ちください', note: DETAIL }
    },
    {
      locale: 'ja',
      button: '日本語',
      pending: false,
      texts: { badge: '準備完了', status: 'すべての変更を保存しました', hint: '', note: '完了' }
    },
    {
      locale: 'ru',
      button: 'Русский',
      pending: true,
      texts: { badge: 'Занято', status: 'Синхронизация…', hint: 'Подождите', note: DETAIL }
    },
    {
      locale: 'ru',
      button: 'Русский',
      pending: false,
      texts: { badge: 'Готово', status: 'Все изменения сохранены', hint: '', note: 'Выполнено' }
    }
  ])('pending $pending in $locale', async ({ locale, button, pending, texts }) => {
    await rendered()
    await switchTo(button, locale)
    setPending(pending)
    await expect.poll(saveState).toEqual(texts)
  })
})

/**
 * The attributes the search unit writes.
 *
 * @returns Each attribute's value, by element and attribute.
 */
function attributes(): Record<string, string | null | undefined> {
  const read = (id: string, name: string) => document.getElementById(id)?.getAttribute(name)
  return {
    'search[placeholder]': read('search', 'placeholder'),
    'search[title]': read('search', 'title'),
    'clear[aria-label]': read('clear', 'aria-label'),
    'logo[alt]': read('logo', 'alt')
  }
}

describe('attributes are translated like the text around them', () => {
  test.each<{ locale: string; button: string; values: Record<string, string> }>([
    {
      locale: 'en',
      button: 'English',
      values: {
        'search[placeholder]': 'Search messages',
        'search[title]': 'Search by sender or subject',
        'clear[aria-label]': 'Clear the search',
        'logo[alt]': 'Intlify logo'
      }
    },
    {
      locale: 'ja',
      button: '日本語',
      values: {
        'search[placeholder]': 'メッセージを検索',
        'search[title]': '差出人か件名で検索',
        'clear[aria-label]': '検索をクリア',
        'logo[alt]': 'Intlify のロゴ'
      }
    },
    {
      locale: 'ru',
      button: 'Русский',
      values: {
        'search[placeholder]': 'Поиск сообщений',
        'search[title]': 'Поиск по отправителю или теме',
        'clear[aria-label]': 'Очистить поиск',
        'logo[alt]': 'Логотип Intlify'
      }
    }
  ])('in $locale', async ({ locale, button, values }) => {
    await rendered()
    await switchTo(button, locale)
    await expect.poll(attributes).toEqual(values)
    // A screen reader names the clear button by its translated label.
    expect(page.getByRole('button', { name: values['clear[aria-label]'] }).element()).toBe(
      document.getElementById('clear')
    )
  })
})

test('the clear button empties the search field', async () => {
  await rendered()
  await switchTo('English', 'en')
  const field = page.getByRole('searchbox')
  await field.fill('invoice')
  await page.getByRole('button', { name: 'Clear the search' }).click()
  expect((field.element() as HTMLInputElement).value).toBe('')
})
