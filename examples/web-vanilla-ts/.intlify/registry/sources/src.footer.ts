/**
 * @license MIT
 * @author kazuya kawaguchi (a.k.a. kazupon)
 */

import { intent } from 'intlify'

/**
 * Show the copyright notice with the year the page was published. The
 * message leaves the year unannotated, so the number is written as it is,
 * without grouping, in every locale.
 *
 * @param year - The year the page was published.
 */
export function render(year: number): void {
  const notice = document.querySelector('#copyright')!

  notice.textContent = intent('© {$year}', { year })
}
