import { afterEach, expect, test, vi } from 'vite-plus/test'

import { hasPassed, kept } from '../src/passed.ts'

// The tests in `tests/dom` run what a page records in a browser.

afterEach(() => {
  vi.unstubAllGlobals()
  Reflect.deleteProperty(globalThis, Symbol.for('intlify.passed'))
})

test.each([
  { where: 'there is no page', page: undefined },
  { where: 'a test has put one of a title alone', page: { title: '' } },
  { where: 'a test has put one of elements that are none', page: { createElement: () => ({}) } }
])('a value is recorded, and read as HTML, where $where', ({ page }) => {
  vi.stubGlobal('document', page)
  const value = '<b>Fish</b> &amp; chips'
  expect(kept(value)).toBe(value)
  expect(hasPassed(value)).toBe(true)
  expect(hasPassed('Fish')).toBe(true)
  expect(hasPassed('& chips')).toBe(true)
  expect(hasPassed('Pepper')).toBe(false)
})

// What happy-dom 21 makes of each.
test.each([
  { source: 'Settings > Privacy', texts: ['Settings >', ' Privacy'] },
  { source: '<b>Cart -> Checkout</b>', texts: ['Cart ->', ' Checkout'] },
  { source: '<p>Cart --> Checkout</p>', texts: ['Cart ', 'Cart -->', ' Checkout'] },
  { source: 'I <3 you', texts: ['I ', ' you'] },
  { source: '<b>Total <= limit</b>', texts: ['Total ', ' limit'] },
  { source: '<p>Fish &amp; chips > Peas</p>', texts: ['Fish & chips >', ' Peas'] },
  { source: 'Ada --!> Bea', texts: ['Ada ', 'Ada --!>', ' Bea'] },
  { source: 'Ada > Bea</b >Cid', texts: ['Ada >', ' Bea', 'Cid'] },
  { source: 'Ada > Bea<!3>Cid', texts: ['Ada >', ' Bea', 'Cid'] },
  { source: 'Ada > Bea<?3>Cid', texts: ['Ada >', ' Bea', 'Cid'] },
  { source: 'Ada > Bea</b', texts: ['Ada >', ' Bea</b'] }
])('each text that happy-dom makes of $source has passed', ({ source, texts }) => {
  vi.stubGlobal('happyDOM', {})
  kept(source)
  expect(texts.filter(text => !hasPassed(text))).toEqual([])
})

test('the name of a tag is no text in happy-dom', () => {
  vi.stubGlobal('happyDOM', {})
  kept('Ada > Bea<br>Cid')
  expect(hasPassed('r')).toBe(false)
})

test('what follows a sign in a value is no text of its own in a browser', () => {
  kept('<p>Settings > Privacy</p>')
  expect(hasPassed('Settings > Privacy')).toBe(true)
  expect(hasPassed('Privacy')).toBe(false)
})

test('many values are recorded where a test has put a page of a title alone', () => {
  vi.stubGlobal('document', { title: '' })
  for (let index = 0; index <= 1000; index++) {
    expect(kept(`<b>Row ${index}</b>`)).toBe(`<b>Row ${index}</b>`)
  }
})
