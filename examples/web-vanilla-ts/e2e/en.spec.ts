import { expect, test } from '@playwright/test'

/** The text of each element, exactly, with the isolating controls around each value. */
const EN = {
  save: 'Save',
  heading: 'Welcome',
  first: 'Hello ⁨Ada⁩!',
  second: 'Hello ⁨Ada⁩!',
  brand: 'Intlify'
}

test('the built example shows its text in en', async ({ page }) => {
  const errors: string[] = []
  page.on('pageerror', error => errors.push(error.message))
  await page.goto('/')
  await expect(page.locator('#save')).not.toBeEmpty()
  for (const [id, text] of Object.entries(EN)) {
    expect(await page.locator(`#${id}`).textContent(), id).toBe(text)
  }
  expect(errors).toEqual([])
})
