/**
 * @license MIT
 * @author kazuya kawaguchi (a.k.a. kazupon)
 */

import { createLocalizer } from 'intlify/runtime'

import * as page from './page'

const count = document.querySelector<HTMLInputElement>('#count')!
const pending = document.querySelector<HTMLInputElement>('#pending')!
const field = document.querySelector<HTMLInputElement>('#search')!
const clear = document.querySelector<HTMLButtonElement>('#clear')!
const role = document.querySelector<HTMLSelectElement>('#role')!
const used = document.querySelector<HTMLInputElement>('#used')!
const currency = document.querySelector<HTMLSelectElement>('#currency')!
const viewing = document.querySelector<HTMLInputElement>('#count-viewers')!
const zone = document.querySelector<HTMLSelectElement>('#zone')!
/** The locale the page starts in. */
/* @intlify { "noIntent": "A locale tag" } */
const START = 'en'
// The locale chosen last, which the renders after it show.
let current = START
// The number of the render started last.
let latest = 0

/** What the server says while it saves; it is shown as it is, in any locale. */
/* @intlify { "noIntent": "Server-provided text" } */
const DETAIL = 'PUT /drafts/3 (2 of 3)'

/**
 * How many messages the page shows: the count input's number, or none while
 * it holds no number or a negative one.
 *
 * @returns The count.
 */
function messages(): number {
  const value = count.valueAsNumber
  return Number.isFinite(value) && value >= 0 ? value : 0
}

/**
 * How many seats the workspace uses: the seats input's number, or none while
 * it holds no number or a negative one.
 *
 * @returns The count.
 */
function seats(): number {
  const value = used.valueAsNumber
  return Number.isFinite(value) && value >= 0 ? value : 0
}

/** The plan's price in each currency the page offers. */
const PRICES: Readonly<Record<string, number>> = { USD: 1234.5, EUR: 1150, JPY: 182000 }

/**
 * How many people view the invoice: the viewers input's number, or none
 * while it holds no number or a negative one.
 *
 * @returns The count.
 */
function viewers(): number {
  const value = viewing.valueAsNumber
  return Number.isFinite(value) && value >= 0 ? value : 0
}

/** When the document was last updated: an instant, 2026-12-14 03:04 UTC. */
const UPDATED = new Date(Date.UTC(2026, 11, 14, 3, 4))

/** The day the document is due, which has no time zone. */
const DUE = '2026-12-24'

/**
 * Render the page in `locale` and the time zone the page chooses. The first
 * Localizer for a locale loads that locale's module; switching back to a
 * locale, or to another time zone, only creates another Localizer and
 * renders again. While a locale loads, a render started after it may finish
 * first, so a render that another started after it changes nothing when its
 * Localizer is ready.
 *
 * @param locale - One of the requested locales.
 */
async function show(locale: string): Promise<void> {
  current = locale
  const render = ++latest
  const localizer = await createLocalizer({ locale, timeZone: zone.value })
  if (render !== latest) {
    return
  }
  // Only the page's module is instantiated here; each module it imports a
  // part from is instantiated for the same Localizer when the page first
  // reads that part.
  const { default: Page } = localizer.instantiate(page)
  new Page().show({
    messages: messages(),
    pending: pending.checked,
    detail: DETAIL,
    role: role.value,
    seats: seats(),
    price: { value: PRICES[currency.value] ?? 0, currency: currency.value },
    viewers: viewers(),
    updated: UPDATED,
    due: DUE
  })
  document.documentElement.lang = localizer.locale
}

await show(START)
for (const button of document.querySelectorAll<HTMLButtonElement>('button[data-locale]')) {
  button.addEventListener('click', () => void show(button.dataset.locale ?? START))
}
count.addEventListener('input', () => void show(current))
pending.addEventListener('change', () => void show(current))
role.addEventListener('change', () => void show(current))
used.addEventListener('input', () => void show(current))
currency.addEventListener('change', () => void show(current))
viewing.addEventListener('input', () => void show(current))
zone.addEventListener('change', () => void show(current))
// Registered once, not by `show`, which runs again for every locale.
clear.addEventListener('click', () => {
  field.value = ''
})
