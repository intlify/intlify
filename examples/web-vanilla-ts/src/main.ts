/**
 * @license MIT
 * @author kazuya kawaguchi (a.k.a. kazupon)
 */

import { createLocalizer } from 'intlify/runtime'

import * as app from './app'

/**
 * Render the page in `locale`. Every locale was prepared by the first call,
 * so switching only creates another Localizer and renders again.
 *
 * @param locale - One of the requested locales.
 */
async function show(locale: string): Promise<void> {
  const localizer = await createLocalizer({ locale })
  localizer.instantiate(app).render('Ada')
  document.documentElement.lang = localizer.locale
}

await show('en')
for (const button of document.querySelectorAll<HTMLButtonElement>('button[data-locale]')) {
  button.addEventListener('click', () => void show(button.dataset.locale ?? 'en'))
}
