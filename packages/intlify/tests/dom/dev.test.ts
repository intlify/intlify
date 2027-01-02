import { afterEach, beforeEach, describe, expect, test, vi } from 'vite-plus/test'

import { unlocalizedText } from '../../src/dev.ts'
import { checkPage } from '../../src/page.ts'
import { kept, recorded } from '../../src/passed.ts'

const { title } = document
let main: HTMLElement

/** Forget what passed on this page, as a page that loads again does. */
function forget(): void {
  Reflect.deleteProperty(globalThis, Symbol.for('intlify.passed'))
}

/**
 * The text of the one message of a locale's module.
 *
 * @param locale - The locale.
 * @param text - The text it formats to.
 * @returns The text, as a page is given it.
 */
function given(locale: string, text: string): string {
  const module = { locale, parameters: [[]], kinds: [[]], messages: [() => text] }
  return recorded(module).messages[0]!([], { fail: () => {}, timeZone: 'UTC' })
}

beforeEach(() => {
  forget()
  // The title of the page the tests run on is not theirs.
  document.title = ''
  main = document.createElement('main')
  document.body.append(main)
})

afterEach(() => {
  main.remove()
  document.title = title
  forget()
})

describe('unlocalizedText', () => {
  test('a page nothing of a development build gave a text is not read', () => {
    main.append('Inbox')
    expect(() => unlocalizedText()).toThrow(
      'intlify: unlocalizedText() reads a page of the dev server'
    )
  })

  test('a page whose text all passed gives none', () => {
    main.append(given('ja', '受信トレイ'), ' (3) ', kept('Ada'))
    expect(unlocalizedText()).toEqual([])
  })

  test('each text that did not pass is given with where it is, as often as the page shows it', () => {
    main.innerHTML = `<h1>${given('ja', '受信トレイ')}</h1><p title="Hint">Saved</p><p>Saved</p>`
    expect(unlocalizedText()).toEqual([
      { text: 'Hint', element: 'body > main > p:nth-of-type(1)', attribute: 'title' },
      { text: 'Saved', element: 'body > main > p:nth-of-type(1)', attribute: null },
      { text: 'Saved', element: 'body > main > p:nth-of-type(2)', attribute: null }
    ])
  })

  test('what is put off is given too, though the check of the page tells of none of it', () => {
    const warn = vi.spyOn(console, 'warn')
    main.innerHTML = `<h1>Inbox</h1><p>Open 3 items</p><p>${kept('Ada')} Loading</p>`
    const stop = checkPage(true, ['Inbox', 'Open ', ' items', 'Loading'])
    const texts = unlocalizedText().map(({ text }) => text)
    stop()
    expect(warn).not.toHaveBeenCalled()
    warn.mockRestore()
    expect(texts).toEqual(['Inbox', 'Open 3 items', 'Ada Loading'])
  })

  test('a text of a locale the page showed before has passed, unless the page’s locale is named', () => {
    main.innerHTML = `<h1>${given('en', 'Inbox')}</h1><p>${given('ja', '保存')}</p><b>${kept('Ada')}</b>`
    expect(unlocalizedText()).toEqual([])
    expect(unlocalizedText({})).toEqual([])
    expect(unlocalizedText({ locale: 'ja' })).toEqual([
      { text: 'Inbox', element: 'body > main > h1', attribute: null }
    ])
    expect(unlocalizedText({ locale: 'en' })).toEqual([
      { text: '保存', element: 'body > main > p', attribute: null }
    ])
  })

  test('a locale no message gave a text in is refused, with those one did', () => {
    kept('Ada')
    expect(() => unlocalizedText({ locale: 'ja' })).toThrow(
      'intlify: no message has given the page a text in the locale "ja"; those that did: none'
    )
    given('en', 'Inbox')
    given('ja', '受信トレイ')
    expect(() => unlocalizedText({ locale: 'jp' })).toThrow(
      'intlify: no message has given the page a text in the locale "jp"; those that did: en, ja'
    )
  })
})
