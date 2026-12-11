import { expect, test } from 'vite-plus/test'

// The page is the example's index.html, which renders itself; an error it
// throws fails the run.

/** The text of each element, exactly, with the isolating controls around each value. */
const EN = {
  save: 'Save',
  heading: 'Welcome',
  first: 'Hello \u2068Ada\u2069!',
  second: 'Hello \u2068Ada\u2069!',
  brand: 'Intlify'
}

function shown(): Record<string, string | null | undefined> {
  return Object.fromEntries(
    Object.keys(EN).map(id => [id, document.getElementById(id)?.textContent])
  )
}

test('the example page shows its text in en', async () => {
  await expect.poll(() => document.getElementById('save')?.textContent).not.toBe('')
  expect(shown()).toEqual(EN)
})
