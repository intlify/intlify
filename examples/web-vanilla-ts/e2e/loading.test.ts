import { expect, test } from 'vite-plus/test'

// The example's production build, which the tests' setup makes and the test
// server serves at /built/, opens in a frame of its own, so the requests the
// frame's page makes are those of the built page alone.

/**
 * The locales whose generated module the page in `frame` requested, once for
 * each request, in order. The services module the locale modules share is
 * not one of them.
 *
 * @param frame - The frame the built page is in.
 * @returns The locales.
 */
function requested(frame: HTMLIFrameElement): string[] {
  return frame
    .contentWindow!.performance.getEntriesByType('resource')
    .flatMap(entry => /\/built\/assets\/(en|ja|ru)-[\w-]+\.js$/.exec(entry.name)?.[1] ?? [])
}

/**
 * Opens the built page in a frame and waits until it has rendered itself.
 *
 * @returns The frame.
 */
async function opened(): Promise<HTMLIFrameElement> {
  const frame = document.createElement('iframe')
  frame.src = '/built/'
  document.body.append(frame)
  await expect
    .poll(() => frame.contentDocument?.getElementById('save')?.textContent, { timeout: 10_000 })
    .toBe('Save')
  return frame
}

/**
 * Clicks the button of the built page that selects `locale`, and waits until
 * the page is in that locale.
 *
 * @param frame - The frame the built page is in.
 * @param locale - The locale.
 */
async function select(frame: HTMLIFrameElement, locale: string): Promise<void> {
  frame
    .contentDocument!.querySelector<HTMLButtonElement>(`button[data-locale="${locale}"]`)!
    .click()
  await expect.poll(() => frame.contentDocument!.documentElement.lang).toBe(locale)
}

test('a production build loads the module of the locale it starts in, and no other', async () => {
  const frame = await opened()
  expect(requested(frame)).toEqual(['en'])
  frame.remove()
})

test('a production build loads a locale once, when the page first switches to it', async () => {
  const frame = await opened()
  await select(frame, 'ja')
  expect(requested(frame)).toEqual(['en', 'ja'])
  await select(frame, 'en')
  await select(frame, 'ja')
  expect(requested(frame)).toEqual(['en', 'ja'])
  frame.remove()
})
