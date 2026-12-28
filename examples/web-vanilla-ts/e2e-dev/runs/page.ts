/**
 * @license MIT
 * @author kazuya kawaguchi (a.k.a. kazupon)
 */

import { createLocalizer } from 'intlify/runtime'
import { expect, test } from 'vite-plus/test'

import * as app from '../../src/app.ts'

// What a project writes to test its page in Node. `runs.test.ts` runs it.

test('the page is written in the locale asked for', async () => {
  const elements: Record<string, { textContent: string }> = {}
  const document = {
    querySelector: (selector: string) => (elements[selector] ??= { textContent: '' })
  }
  Object.assign(globalThis, { document })
  const localizer = await createLocalizer({ locale: 'ja' })
  localizer.instantiate(app).render('Ada')
  expect(elements['#save'].textContent).toBe('保存')
})
