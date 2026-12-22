/**
 * @license MIT
 * @author kazuya kawaguchi (a.k.a. kazupon)
 */

/**
 * What a test of a page on the dev server uses.
 *
 * {@link unlocalizedText} reads the page the test runs in, so a test that
 * opens a page of the application in each locale can assert that nothing on
 * it is left as written. It works on the dev server and in the tests that
 * run on it, such as in Vitest's browser mode; a production build holds no
 * record of what passed through Intlify.
 *
 * @module
 */

import { givenLocales, isRecording } from './passed.ts'
import { shownIn } from './shown.ts'
import { isUnlocalized, locator } from './unlocalized.ts'

import type { UnlocalizedText } from './report.ts'

export type { UnlocalizedText } from './report.ts'

/**
 * What {@link unlocalizedText} takes.
 */
export interface UnlocalizedTextOptions {
  /**
   * The locale the page shows now. With it, a text is localized only when a
   * message of this locale gave it, so that one left from another locale
   * after the page changed its own is found too. Without it, a message of
   * any locale will do.
   */
  readonly locale?: string
}

/**
 * The text the page shows now that did not pass through Intlify: that no
 * `intent()` or `intentNodes()` gave, that no `noIntent()` keeps, and that
 * no element marked `translate="no"` holds. In the source locale, a text
 * that is the same as one Intlify gave is not told apart from it, so ask in
 * another locale, and name it.
 *
 * @param options - The locale the page shows.
 * @returns Each text, with where it is on the page.
 * @throws {Error} When no module of a development build has given the page a text, as in a production build, or no message in the locale named has.
 */
export function unlocalizedText({ locale }: UnlocalizedTextOptions = {}): UnlocalizedText[] {
  if (!isRecording()) {
    throw new Error(
      'intlify: unlocalizedText() reads a page of the dev server, or of a test that runs on it, once the application has shown its text'
    )
  }
  const given = givenLocales()
  if (locale !== undefined && !given.includes(locale)) {
    throw new Error(
      `intlify: no message has given the page a text in the locale ${JSON.stringify(locale)}; those that did: ${given.join(', ') || 'none'}`
    )
  }
  return shownIn(document)
    .filter(shown => isUnlocalized(shown, locale))
    .map(locator())
}
