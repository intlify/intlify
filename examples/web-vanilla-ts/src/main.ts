/**
 * @license MIT
 * @author kazuya kawaguchi (a.k.a. kazupon)
 */

import { createLocalizer } from 'intlify/runtime'

import * as app from './app'
import * as inbox from './inbox'

const count = document.querySelector<HTMLInputElement>('#count')!
let current = 'en'

/**
 * How many messages the page shows: the count input's number, or none while
 * it holds no number.
 *
 * @returns The count.
 */
function messages(): number {
  const value = count.valueAsNumber
  return Number.isFinite(value) ? value : 0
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
  document.documentElement.lang = localizer.locale
  current = locale
}

await show('en')
for (const button of document.querySelectorAll<HTMLButtonElement>('button[data-locale]')) {
  button.addEventListener('click', () => void show(button.dataset.locale ?? 'en'))
}
count.addEventListener('input', () => void show(current))
