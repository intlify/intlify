import { unlocalizedText } from 'intlify/dev'
import { describe, expect, test } from 'vite-plus/test'
import { page } from 'vite-plus/test/browser'

// The page is the example's index.html, which renders itself; an error it
// throws fails the run.

/** How Russian writes 1234 in this browser, which its locale data decides. */
const RU_1234 = new Intl.NumberFormat('ru').format(1234)

/**
 * How `locale` writes an amount of `currency`, which its locale data decides.
 *
 * @param locale - The locale.
 * @param value - The amount's number.
 * @param currency - Its currency code.
 * @returns The amount, isolated.
 */
function money(locale: string, value: number, currency: string): string {
  const text = new Intl.NumberFormat(locale, { style: 'currency', currency }).format(value)
  return `\u2068${text}\u2069`
}

/**
 * How `locale` writes `value` as a percent, which its locale data decides.
 *
 * @param locale - The locale.
 * @param value - The fraction.
 * @returns The percent, isolated.
 */
function percent(locale: string, value: number): string {
  return `\u2068${new Intl.NumberFormat(locale, { style: 'percent' }).format(value)}\u2069`
}

/** When the document was last updated, as the page passes it. */
const UPDATED = new Date(Date.UTC(2026, 11, 14, 3, 4))

/**
 * How `locale` writes the update time in `timeZone`, with the fields
 * `:datetime` shows by default, which its locale data decides.
 *
 * @param locale - The locale.
 * @param timeZone - The time zone the page chose.
 * @returns The date and time, isolated.
 */
function updated(locale: string, timeZone: string): string {
  const text = new Intl.DateTimeFormat(locale, {
    year: 'numeric',
    month: 'short',
    day: 'numeric',
    hour: 'numeric',
    minute: 'numeric',
    timeZone
  }).format(UPDATED)
  return `\u2068${text}\u2069`
}

/**
 * How `locale` writes the due date, 2026-12-24, with a long month, which
 * its locale data decides. The date has no time zone, so none is chosen.
 *
 * @param locale - The locale.
 * @param weekday - Whether the translation adds the weekday.
 * @returns The date, isolated.
 */
function due(locale: string, weekday = false): string {
  const text = new Intl.DateTimeFormat(locale, {
    year: 'numeric',
    month: 'long',
    day: 'numeric',
    ...(weekday ? { weekday: 'long' } : {}),
    timeZone: 'UTC'
  }).format(Date.UTC(2026, 11, 24))
  return `\u2068${text}\u2069`
}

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
  note: 'Done',
  member: '\u2068Ada\u2069 is a member.',
  seats: 'Seats used: \u20687\u2069',
  price: `Price: ${money('en', 1234.5, 'USD')}`,
  discount: `${percent('en', 0.15)} off`,
  viewers: '\u2068Ada\u2069 and \u20682\u2069 other people are viewing this invoice.',
  updated: `Updated ${updated('en', 'Asia/Tokyo')}`,
  due: `Due ${due('en')}`,
  help: 'Read the documentation or ask us.',
  reply: 'We reply within one day.',
  copyright: '© \u20682026\u2069'
}

/**
 * The same elements in British English, which has a translation only of the
 * messages it formats in its own way, and shows the English of the others.
 */
const EN_GB = {
  ...EN,
  price: `Price: ${money('en-GB', 1234.5, 'USD')}`,
  updated: `Updated ${updated('en-GB', 'Asia/Tokyo')}`,
  due: `Due ${due('en-GB')}`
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
  note: '完了',
  member: '\u2068Ada\u2069 さんはメンバーです。',
  seats: '使用中の席: \u20687\u2069',
  price: `価格: ${money('ja', 1234.5, 'USD')}`,
  discount: `${percent('ja', 0.15)}引き`,
  viewers: '\u2068Ada\u2069 さんとほか \u20682\u2069 人がこの請求書を見ています。',
  updated: `更新: ${updated('ja', 'Asia/Tokyo')}`,
  due: `期日: ${due('ja', true)}`,
  help: 'ドキュメントを読むか、お問い合わせください。',
  reply: '1日以内にお返事します。',
  copyright: '© \u20682026\u2069'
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
  note: 'Выполнено',
  member: '\u2068Ada\u2069 — участник.',
  seats: 'Занято \u20687\u2069 мест',
  price: `Цена: ${money('ru', 1234.5, 'USD')}`,
  discount: `Скидка ${percent('ru', 0.15)}`,
  viewers: '\u2068Ada\u2069 и ещё \u20682\u2069 человека просматривают этот счёт.',
  updated: `Обновлено ${updated('ru', 'Asia/Tokyo')}`,
  due: `Срок: ${due('ru')}`,
  help: 'Спросите нас или прочитайте документацию.',
  reply: 'Мы ответим в течение одного дня.',
  copyright: '© \u20682026\u2069'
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
  await page.getByRole('button', { name, exact: true }).click()
  await expect.poll(lang).toBe(locale)
}

test('the example page shows its text in en', async () => {
  await rendered()
  expect(shown()).toEqual(EN)
})

test('switching to en-GB translates what it formats in its own way, and falls back to en', async () => {
  await rendered()
  await switchTo('English (UK)', 'en-GB')
  expect(shown()).toEqual(EN_GB)
  // Each of the three reads as English itself does not write it.
  for (const id of ['price', 'updated', 'due'] as const) {
    expect(EN_GB[id]).not.toBe(EN[id])
  }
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

describe('all the page shows passed through Intlify', () => {
  test.each<{ locale: string; button: string; pending: boolean; badge: string }>([
    { locale: 'en', button: 'English', pending: false, badge: 'Ready' },
    { locale: 'en', button: 'English', pending: true, badge: 'Busy' },
    { locale: 'en-GB', button: 'English (UK)', pending: false, badge: 'Ready' },
    { locale: 'en-GB', button: 'English (UK)', pending: true, badge: 'Busy' },
    { locale: 'ja', button: '日本語', pending: false, badge: '準備完了' },
    { locale: 'ja', button: '日本語', pending: true, badge: '処理中' },
    { locale: 'ru', button: 'Русский', pending: false, badge: 'Готово' },
    { locale: 'ru', button: 'Русский', pending: true, badge: 'Занято' }
  ])('in $locale, saving: $pending', async ({ locale, button, pending, badge }) => {
    await rendered()
    await switchTo(button, locale)
    setPending(pending)
    await expect.poll(() => saveState().badge).toBe(badge)
    expect(unlocalizedText({ locale })).toEqual([])
  })

  test.each([
    { text: 'Welcome back', why: 'written past it' },
    { text: EN.heading, why: 'left from the locale before' }
  ])('and a text $why is found', async ({ text }) => {
    await rendered()
    await switchTo('English', 'en')
    await switchTo('日本語', 'ja')
    const heading = document.getElementById('heading')!
    const given = heading.textContent
    heading.textContent = text
    expect(unlocalizedText({ locale: 'ja' })).toEqual([
      { text, element: 'h1#heading', attribute: null }
    ])
    heading.textContent = given
    expect(unlocalizedText({ locale: 'ja' })).toEqual([])
  })
})

describe('the inbox shows the plural form its count needs', () => {
  test.each<{ locale: string; button: string; count: number; text: string }>([
    { locale: 'en', button: 'English', count: 0, text: 'No messages' },
    { locale: 'en', button: 'English', count: -1, text: 'No messages' },
    { locale: 'en', button: 'English', count: 1, text: '\u20681\u2069 message' },
    { locale: 'en', button: 'English', count: 21, text: '\u206821\u2069 messages' },
    { locale: 'en', button: 'English', count: 1234, text: '\u20681,234\u2069 messages' },
    { locale: 'en-GB', button: 'English (UK)', count: 0, text: 'No messages' },
    { locale: 'en-GB', button: 'English (UK)', count: 1, text: '\u20681\u2069 message' },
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

/**
 * Chooses the member's role, as a visitor does.
 *
 * @param role - The role's value.
 */
function choose(role: string): void {
  const select = document.querySelector<HTMLSelectElement>('#role')!
  select.value = role
  select.dispatchEvent(new Event('change'))
}

/**
 * Enters how many seats are used, as a visitor does.
 *
 * @param count - The count to enter.
 */
function enterSeats(count: number): void {
  const input = document.querySelector<HTMLInputElement>('#used')!
  input.value = String(count)
  input.dispatchEvent(new Event('input'))
}

describe('the member sentence follows the role', () => {
  test.each<{ locale: string; button: string; role: string; text: string }>([
    {
      locale: 'en',
      button: 'English',
      role: 'admin',
      text: '\u2068Ada\u2069 manages this workspace.'
    },
    { locale: 'en', button: 'English', role: 'guest', text: '\u2068Ada\u2069 is a guest.' },
    {
      locale: 'ja',
      button: '日本語',
      role: 'admin',
      text: '\u2068Ada\u2069 さんはこのワークスペースの管理者です。'
    },
    { locale: 'ja', button: '日本語', role: 'guest', text: '\u2068Ada\u2069 さんはゲストです。' },
    {
      locale: 'ru',
      button: 'Русский',
      role: 'admin',
      text: '\u2068Ada\u2069 управляет этим пространством.'
    },
    { locale: 'ru', button: 'Русский', role: 'guest', text: '\u2068Ada\u2069 — гость.' }
  ])('$role in $locale', async ({ locale, button, role, text }) => {
    await rendered()
    await switchTo(button, locale)
    choose(role)
    await expect.poll(() => document.getElementById('member')?.textContent).toBe(text)
  })
})

describe('the seats take the form their count needs', () => {
  test.each<{ locale: string; button: string; count: number; text: string }>([
    { locale: 'en', button: 'English', count: 1, text: 'Seats used: \u20681\u2069' },
    { locale: 'en', button: 'English', count: -1, text: 'Seats used: \u20680\u2069' },
    // The source leaves the count unannotated, so en and ja do not group
    // it; the ru translation formats it with `:number`, so ru does.
    { locale: 'en', button: 'English', count: 1234, text: 'Seats used: \u20681234\u2069' },
    { locale: 'ja', button: '日本語', count: 1, text: '使用中の席: \u20681\u2069' },
    { locale: 'ja', button: '日本語', count: 1234, text: '使用中の席: \u20681234\u2069' },
    { locale: 'ru', button: 'Русский', count: 1, text: 'Занято \u20681\u2069 место' },
    { locale: 'ru', button: 'Русский', count: 3, text: 'Занято \u20683\u2069 места' },
    { locale: 'ru', button: 'Русский', count: 5, text: 'Занято \u20685\u2069 мест' },
    { locale: 'ru', button: 'Русский', count: 21, text: 'Занято \u206821\u2069 место' },
    { locale: 'ru', button: 'Русский', count: 1234, text: `Занято \u2068${RU_1234}\u2069 места` }
  ])('$count in $locale', async ({ locale, button, count, text }) => {
    await rendered()
    await switchTo(button, locale)
    enterSeats(count)
    await expect.poll(() => document.getElementById('seats')?.textContent).toBe(text)
  })
})

/**
 * Chooses the currency the account pays in, as a visitor does.
 *
 * @param currency - The currency's code.
 */
function pay(currency: string): void {
  const select = document.querySelector<HTMLSelectElement>('#currency')!
  select.value = currency
  select.dispatchEvent(new Event('change'))
}

/**
 * Enters how many people view the invoice, as a visitor does.
 *
 * @param count - The count to enter.
 */
function enterViewers(count: number): void {
  const input = document.querySelector<HTMLInputElement>('#count-viewers')!
  input.value = String(count)
  input.dispatchEvent(new Event('input'))
}

describe('the price is written in the currency the account pays in', () => {
  test.each<{ locale: string; button: string; currency: string; value: number; label: string }>([
    { locale: 'en', button: 'English', currency: 'EUR', value: 1150, label: 'Price: ' },
    { locale: 'en', button: 'English', currency: 'JPY', value: 182000, label: 'Price: ' },
    { locale: 'en-GB', button: 'English (UK)', currency: 'JPY', value: 182000, label: 'Price: ' },
    { locale: 'ja', button: '日本語', currency: 'JPY', value: 182000, label: '価格: ' },
    { locale: 'ru', button: 'Русский', currency: 'EUR', value: 1150, label: 'Цена: ' }
  ])('$currency in $locale', async ({ locale, button, currency, value, label }) => {
    await rendered()
    await switchTo(button, locale)
    pay(currency)
    await expect
      .poll(() => document.getElementById('price')?.textContent)
      .toBe(`${label}${money(locale, value, currency)}`)
  })
})

describe('the viewers besides the first are counted with :offset', () => {
  test.each<{ locale: string; button: string; count: number; text: string }>([
    { locale: 'en', button: 'English', count: 0, text: 'No one is viewing this invoice.' },
    { locale: 'en', button: 'English', count: -1, text: 'No one is viewing this invoice.' },
    {
      locale: 'en',
      button: 'English',
      count: 1,
      text: '\u2068Ada\u2069 is viewing this invoice.'
    },
    {
      locale: 'en',
      button: 'English',
      count: 2,
      text: '\u2068Ada\u2069 and \u20681\u2069 other person are viewing this invoice.'
    },
    {
      locale: 'ja',
      button: '日本語',
      count: 1,
      text: '\u2068Ada\u2069 さんがこの請求書を見ています。'
    },
    {
      locale: 'ru',
      button: 'Русский',
      count: 2,
      text: '\u2068Ada\u2069 и ещё \u20681\u2069 человек просматривают этот счёт.'
    },
    {
      locale: 'ru',
      button: 'Русский',
      count: 6,
      text: '\u2068Ada\u2069 и ещё \u20685\u2069 человек просматривают этот счёт.'
    }
  ])('$count in $locale', async ({ locale, button, count, text }) => {
    await rendered()
    await switchTo(button, locale)
    enterViewers(count)
    await expect.poll(() => document.getElementById('viewers')?.textContent).toBe(text)
  })
})

describe('a count of viewers that is not an integer is rounded by :integer', () => {
  // 2.5 rounds to 3, as the locale's number formatting would show it, so
  // two viewers besides the first are counted; truncation would count one.
  test.each<{ locale: string; button: string; text: string }>([
    {
      locale: 'en',
      button: 'English',
      text: '\u2068Ada\u2069 and \u20682\u2069 other people are viewing this invoice.'
    },
    {
      locale: 'ja',
      button: '日本語',
      text: '\u2068Ada\u2069 さんとほか \u20682\u2069 人がこの請求書を見ています。'
    },
    {
      locale: 'ru',
      button: 'Русский',
      text: '\u2068Ada\u2069 и ещё \u20682\u2069 человека просматривают этот счёт.'
    }
  ])('2.5 in $locale', async ({ locale, button, text }) => {
    await rendered()
    await switchTo(button, locale)
    enterViewers(2.5)
    await expect.poll(() => document.getElementById('viewers')?.textContent).toBe(text)
  })
})

/**
 * Chooses the page's time zone, as a visitor does.
 *
 * @param timeZone - The time zone to choose.
 */
function chooseZone(timeZone: string): void {
  const select = document.querySelector<HTMLSelectElement>('#zone')!
  select.value = timeZone
  select.dispatchEvent(new Event('change'))
}

describe('the update follows the time zone, and the due date does not', () => {
  test.each<{ locale: string; button: string; label: string; due: string }>([
    { locale: 'en', button: 'English', label: 'Updated ', due: `Due ${due('en')}` },
    { locale: 'en-GB', button: 'English (UK)', label: 'Updated ', due: `Due ${due('en-GB')}` },
    { locale: 'ja', button: '日本語', label: '更新: ', due: `期日: ${due('ja', true)}` },
    { locale: 'ru', button: 'Русский', label: 'Обновлено ', due: `Срок: ${due('ru')}` }
  ])('in $locale', async ({ locale, button, label, due: dueText }) => {
    await rendered()
    await switchTo(button, locale)
    try {
      chooseZone('America/Los_Angeles')
      await expect
        .poll(() => document.getElementById('updated')?.textContent)
        .toBe(`${label}${updated(locale, 'America/Los_Angeles')}`)
      expect(document.getElementById('due')?.textContent).toBe(dueText)
      // The same instant reads another day in Tokyo.
      expect(updated(locale, 'America/Los_Angeles')).not.toBe(updated(locale, 'Asia/Tokyo'))
    } finally {
      chooseZone('Asia/Tokyo')
      await expect
        .poll(() => document.getElementById('updated')?.textContent)
        .toBe(`${label}${updated(locale, 'Asia/Tokyo')}`)
    }
  })
})

/**
 * The nodes of an assembled sentence: each Text node's text, and each
 * element as its tag name and its text.
 *
 * @param id - The id of the element that holds the sentence.
 * @returns The nodes, in order.
 */
function nodesOf(id: string): unknown[] {
  const box = document.getElementById(id)!
  return [...box.childNodes].map(node =>
    node.nodeType === Node.TEXT_NODE
      ? node.textContent
      : { [(node as Element).localName]: node.textContent }
  )
}

describe('the help sentence places its link and emphasis where each locale puts them', () => {
  test.each<{ locale: string; button: string; nodes: unknown[]; link: string }>([
    {
      locale: 'en',
      button: 'English',
      nodes: ['Read the ', { a: 'documentation' }, ' or ', { strong: 'ask us' }, '.'],
      link: 'documentation'
    },
    {
      locale: 'ja',
      button: '日本語',
      nodes: [{ a: 'ドキュメント' }, 'を読むか、', { strong: 'お問い合わせ' }, 'ください。'],
      link: 'ドキュメント'
    },
    {
      locale: 'ru',
      button: 'Русский',
      nodes: [{ strong: 'Спросите нас' }, ' или прочитайте ', { a: 'документацию' }, '.'],
      link: 'документацию'
    }
  ])('in $locale', async ({ locale, button, nodes, link }) => {
    await rendered()
    await switchTo(button, locale)
    await expect.poll(() => nodesOf('help')).toEqual(nodes)
    // The page's own element, with its own attributes, holds the text.
    const anchor = page.getByRole('link', { name: link }).element()
    expect(anchor.getAttribute('href')).toBe('/docs')
    expect(anchor.parentElement).toBe(document.getElementById('help'))
  })
})

/**
 * The part of the page drawn as markup.
 *
 * @returns Its heading, its key, what the key is called, and what it does.
 */
function shortcuts(): (string | null | undefined)[] {
  const panel = document.getElementById('shortcuts')!
  const key = panel.querySelector('kbd')
  return [
    panel.querySelector('h2')?.textContent,
    key?.textContent,
    key?.title,
    panel.querySelector('dd')?.textContent
  ]
}

describe('a part drawn as markup shows each of its texts in its place', () => {
  test.each<{ locale: string; button: string; texts: string[] }>([
    {
      locale: 'en',
      button: 'English',
      texts: ['Keyboard shortcuts', '/', 'Slash', 'Find a message']
    },
    {
      locale: 'ja',
      button: '日本語',
      texts: ['キーボードショートカット', '/', 'スラッシュ', 'メッセージを探す']
    },
    {
      locale: 'ru',
      button: 'Русский',
      texts: ['Горячие клавиши', '/', 'Косая черта', 'Найти сообщение']
    }
  ])('in $locale', async ({ locale, button, texts }) => {
    await rendered()
    await switchTo(button, locale)
    expect(shortcuts()).toEqual(texts)
  })
})

describe('the reply sentence shares the help sentence’s mapping', () => {
  // Both sentences take their elements from one `const` at the top level
  // of the unit; the emphasis moves with each locale's word order.
  test.each<{ locale: string; button: string; nodes: unknown[] }>([
    {
      locale: 'en',
      button: 'English',
      nodes: ['We reply within ', { strong: 'one day' }, '.']
    },
    { locale: 'ja', button: '日本語', nodes: [{ strong: '1日以内' }, 'にお返事します。'] },
    {
      locale: 'ru',
      button: 'Русский',
      nodes: ['Мы ответим ', { strong: 'в течение одного дня' }, '.']
    }
  ])('in $locale', async ({ locale, button, nodes }) => {
    await rendered()
    await switchTo(button, locale)
    await expect.poll(() => nodesOf('reply')).toEqual(nodes)
  })
})

describe('a year given for an unannotated placeholder is not grouped', () => {
  // The inbox's count, which its message annotates with `:number`, is
  // still grouped (see the inbox's plural forms above).
  test.each<{ locale: string; button: string }>([
    { locale: 'en', button: 'English' },
    { locale: 'ja', button: '日本語' },
    { locale: 'ru', button: 'Русский' }
  ])('in $locale', async ({ locale, button }) => {
    await rendered()
    await switchTo(button, locale)
    expect(document.querySelector('footer')?.textContent).toBe('© \u20682026\u2069 Intlify')
  })
})
