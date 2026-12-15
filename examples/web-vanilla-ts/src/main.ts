/**
 * @license MIT
 * @author kazuya kawaguchi (a.k.a. kazupon)
 */

import { createLocalizer } from 'intlify/runtime'

import * as app from './app'
import * as billing from './billing'
import * as inbox from './inbox'
import * as members from './members'
import * as search from './search'
import * as status from './status'

const count = document.querySelector<HTMLInputElement>('#count')!
const pending = document.querySelector<HTMLInputElement>('#pending')!
const field = document.querySelector<HTMLInputElement>('#search')!
const clear = document.querySelector<HTMLButtonElement>('#clear')!
const role = document.querySelector<HTMLSelectElement>('#role')!
const used = document.querySelector<HTMLInputElement>('#used')!
const currency = document.querySelector<HTMLSelectElement>('#currency')!
const viewing = document.querySelector<HTMLInputElement>('#count-viewers')!
let current = 'en'

/** What the server says while it saves; it is shown as it is, in any locale. */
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

/**
 * Render the page in `locale`. Every locale was prepared by the first call,
 * so switching only creates another Localizer and renders again.
 *
 * @param locale - One of the requested locales.
 */
async function show(locale: string): Promise<void> {
  const localizer = await createLocalizer({ locale })
  localizer.instantiate(app).render('Ada')
  localizer.instantiate(inbox).render(messages(), 12.3)
  localizer.instantiate(status).render(pending.checked, DETAIL)
  localizer.instantiate(search).render()
  localizer.instantiate(members).render('Ada', role.value, seats())
  localizer
    .instantiate(billing)
    .render({ value: PRICES[currency.value] ?? 0, currency: currency.value }, 0.15, viewers())
  document.documentElement.lang = localizer.locale
  current = locale
}

await show('en')
for (const button of document.querySelectorAll<HTMLButtonElement>('button[data-locale]')) {
  button.addEventListener('click', () => void show(button.dataset.locale ?? 'en'))
}
count.addEventListener('input', () => void show(current))
pending.addEventListener('change', () => void show(current))
role.addEventListener('change', () => void show(current))
used.addEventListener('input', () => void show(current))
currency.addEventListener('change', () => void show(current))
viewing.addEventListener('input', () => void show(current))
// Registered once, not by `show`, which runs again for every locale.
clear.addEventListener('click', () => {
  field.value = ''
})
