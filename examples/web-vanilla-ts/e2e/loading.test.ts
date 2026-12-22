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
    .flatMap(entry => /\/built\/assets\/(en-GB|en|ja|ru)-[\w-]+\.js$/.exec(entry.name)?.[1] ?? [])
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
 * Clicks the button of the built page that selects `locale`.
 *
 * @param frame - The frame the built page is in.
 * @param locale - The locale.
 */
function press(frame: HTMLIFrameElement, locale: string): void {
  frame
    .contentDocument!.querySelector<HTMLButtonElement>(`button[data-locale="${locale}"]`)!
    .click()
}

/**
 * Clicks the button of the built page that selects `locale`, and waits until
 * the page is in that locale.
 *
 * @param frame - The frame the built page is in.
 * @param locale - The locale.
 */
async function select(frame: HTMLIFrameElement, locale: string): Promise<void> {
  press(frame, locale)
  await expect.poll(() => frame.contentDocument!.documentElement.lang).toBe(locale)
}

/**
 * Chooses the built page's time zone, as a visitor does.
 *
 * @param frame - The frame the built page is in.
 * @param timeZone - The time zone to choose.
 */
function chooseZone(frame: HTMLIFrameElement, timeZone: string): void {
  const select = frame.contentDocument!.querySelector<HTMLSelectElement>('#zone')!
  select.value = timeZone
  select.dispatchEvent(new Event('change'))
}

/** When the document was last updated, as the page passes it. */
const UPDATED = new Date(Date.UTC(2026, 11, 14, 3, 4))

/**
 * How Japanese writes the update time in `timeZone`, with the fields
 * `:datetime` shows by default, which its locale data decides.
 *
 * @param timeZone - The time zone the page chose.
 * @returns The date and time, isolated.
 */
function updatedInJapanese(timeZone: string): string {
  const text = new Intl.DateTimeFormat('ja', {
    year: 'numeric',
    month: 'short',
    day: 'numeric',
    hour: 'numeric',
    minute: 'numeric',
    timeZone
  }).format(UPDATED)
  return `\u2068${text}\u2069`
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

test('a production build shows a locale that loads in the time zone chosen while it loads', async () => {
  const frame = await opened()
  // In one task, so the Japanese module arrives after the time zone changes.
  press(frame, 'ja')
  chooseZone(frame, 'America/Los_Angeles')
  await expect.poll(() => frame.contentDocument!.documentElement.lang).toBe('ja')
  expect(frame.contentDocument!.getElementById('updated')?.textContent).toBe(
    `更新: ${updatedInJapanese('America/Los_Angeles')}`
  )
  frame.remove()
})

test('a production build keeps the locale chosen last, when one chosen before it loads later', async () => {
  const frame = await opened()
  // In one task: English is ready at once, and Japanese loads after it.
  press(frame, 'ja')
  press(frame, 'en')
  await expect.poll(() => requested(frame)).toEqual(['en', 'ja'])
  // The Japanese module has arrived; what waited for it runs well within this.
  await new Promise(resolve => setTimeout(resolve, 500))
  expect(frame.contentDocument!.documentElement.lang).toBe('en')
  expect(frame.contentDocument!.getElementById('save')?.textContent).toBe('Save')
  frame.remove()
})
