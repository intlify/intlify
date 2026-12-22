import { afterEach, beforeEach, describe, expect, test, vi } from 'vite-plus/test'

import { kept } from '../../src/passed.ts'
import { said } from '../../src/report.ts'
import { isUnlocalized, kindOf, locator } from '../../src/unlocalized.ts'

import type { Shown } from '../../src/shown.ts'

// Before the module reads its first element, since it holds the getter it finds.
const next = vi.spyOn(Element.prototype, 'nextElementSibling', 'get')

/**
 * A text the page shows.
 *
 * @param element - The element it is on.
 * @param text - The text.
 * @param attribute - The attribute that holds it, if one does.
 * @returns The text, with where it is.
 */
function shownOn(element: Element, text = 'Saved', attribute: string | null = null): Shown {
  return { text, element, attribute, node: element }
}

/** Forget what passed on this page, as a page that loads again does. */
function forget(): void {
  Reflect.deleteProperty(globalThis, Symbol.for('intlify.passed'))
}

/**
 * Where an element is, as the text it holds is given.
 *
 * @param element - The element.
 * @returns The place.
 */
function placeOf(element: Element): string {
  return locator()(shownOn(element)).element
}

/**
 * The element with the class `at` of a page that holds `html`.
 *
 * @param html - The page's source.
 * @returns The element.
 */
function elementOf(html: string): Element {
  return new DOMParser().parseFromString(html, 'text/html').querySelector('.at')!
}

describe('isUnlocalized', () => {
  beforeEach(forget)
  afterEach(forget)

  /**
   * A text the page shows.
   *
   * @param text - The text.
   * @param attribute - The attribute that holds it, if one does.
   * @returns The text, with where it is.
   */
  const shown = (text: string, attribute: string | null = null): Shown =>
    shownOn(document.body, text, attribute)

  test('a text that passed is not, and any other is', () => {
    kept('Ada')
    expect(isUnlocalized(shown('Ada: 3'))).toBe(false)
    expect(isUnlocalized(shown('Saved'))).toBe(true)
  })

  test('a value that took in a tag, as HTML that stops may, is not, and a text with one is', () => {
    kept('<a title="Open')
    expect(isUnlocalized(shown('Open<b class=', 'title'))).toBe(false)
    expect(isUnlocalized(shown('Open<b class='))).toBe(true)
  })

  test('what the check said, among what else the page logs, is not', () => {
    const texts = [{ text: 'Saved', element: 'p', attribute: null }]
    const message = `[intlify] ${said({ page: '/', lang: 'ja', texts })}`
    expect(isUnlocalized(shown(`Ready\n${message}\nDone`))).toBe(false)
    expect(isUnlocalized(shown('Ready\nDone'))).toBe(true)
  })
})

describe('locator', () => {
  test('each text is given with where it is', () => {
    const element = elementOf('<p id="status" class="at"></p>')
    expect([shownOn(element), shownOn(element, 'Hint', 'title')].map(locator())).toEqual([
      { text: 'Saved', element: 'p#status', attribute: null },
      { text: 'Hint', element: 'p#status', attribute: 'title' }
    ])
  })

  test('the white space of a text is as a page shows it', () => {
    const element = document.createElement('p')
    expect(locator()(shownOn(element, '\n  Saved\n\t 3   items '))).toEqual({
      text: 'Saved 3 items',
      element: 'p',
      attribute: null
    })
  })

  test('the texts of a long list are each given its place, the list walked once', () => {
    const list = document.createElement('ul')
    list.append(...Array.from({ length: 3000 }, () => document.createElement('li')))
    const items = [...list.children]
    next.mockClear()
    const texts = items.map(element => shownOn(element)).map(locator())
    expect(texts.map(({ element }) => element)).toEqual(
      items.map((_, index) => `ul > li:nth-of-type(${index + 1})`)
    )
    // The items, and the list they are in.
    expect(next).toHaveBeenCalledTimes(items.length + 1)
  })

  test.each([
    { html: '<p class="at"></p>', at: 'body > p' },
    { html: '<main><ul><li class="at"></li></ul></main>', at: 'body > main > ul > li' },
    { html: '<p></p><b></b><p class="at"></p>', at: 'body > p:nth-of-type(2)' },
    { html: '<p class="at"></p><b></b><p></p>', at: 'body > p:nth-of-type(1)' },
    { html: '<b></b><p class="at"></p><b></b>', at: 'body > p' },
    {
      html: '<main id="app"><p></p><p><b class="at"></b></p></main>',
      at: 'main#app > p:nth-of-type(2) > b'
    },
    { html: '<main id="app"><p id="note"><b class="at"></b></p></main>', at: 'p#note > b' },
    { html: '<p id="受信-2_b" class="at"></p>', at: 'p#受信-2_b' },
    { html: '<p id="1a" class="at"></p>', at: 'p[id="1a"]' },
    { html: '<p id=":r1:" class="at"></p>', at: 'p[id=":r1:"]' },
    { html: '<p id=\'a "b"\' class="at"></p>', at: 'p[id="a \\"b\\""]' },
    { html: '<p id="a\\b" class="at"></p>', at: String.raw`p[id="a\\b"]` },
    { html: '<p id="a&#10;b" class="at"></p>', at: String.raw`p[id="a\a b"]` },
    { html: '<p id="" class="at"></p>', at: 'body > p' },
    // An ID finds the first one that has it, and no other.
    { html: '<p id="a" class="at"></p><p id="a"></p>', at: 'p#a' },
    { html: '<p id="a"></p><p id="a" class="at"></p>', at: 'body > p:nth-of-type(2)' },
    {
      html: '<main id="app"><p id="a"></p><p id="a"><b class="at"></b></p></main>',
      at: 'main#app > p:nth-of-type(2) > b'
    },
    { html: '<title class="at"></title>', at: 'head > title' },
    { html: '<body class="at"></body>', at: 'body' },
    { html: '<html class="at"></html>', at: 'html' },
    { html: '<body><head-line><b class="at"></b></head-line></body>', at: 'body > head-line > b' },
    // As a word processor has a text that is pasted from it.
    { html: '<o:p class="at"></o:p>', at: String.raw`body > o\:p` },
    { html: '<o:p class="at"></o:p><o:p></o:p>', at: String.raw`body > o\:p:nth-of-type(1)` },
    { html: '<my-app.v2 id="a" class="at"></my-app.v2>', at: String.raw`my-app\.v2#a` },
    { html: '<my-äpp class="at"></my-äpp>', at: 'body > my-äpp' }
  ])('$html is at $at', ({ html, at }) => {
    expect(placeOf(elementOf(html))).toBe(at)
  })

  test('an element in a form is named whatever the fields of the form are', () => {
    const names = ['getAttribute', 'getRootNode', 'id', 'localName', 'parentElement', 'parentNode']
    const siblings = ['nextElementSibling', 'previousElementSibling']
    const fields = [...names, ...siblings].map(name => `<input name="${name}">`).join('')
    const page = `<p></p><form>${fields}<b class="at"></b></form><form></form>`
    expect(placeOf(elementOf(page))).toBe('body > form:nth-of-type(1) > b')
    const named = page.replace('<form>', '<form id="search">')
    expect(placeOf(elementOf(named))).toBe('form#search > b')
  })

  test('each path finds its element', () => {
    const rows = '<li>a</li><li id="row">b</li><li id="row">c <i>d</i></li>'
    const page = new DOMParser().parseFromString(
      `<title>e</title><div><p>f</p></div><main id="app"><ul>${rows}</ul><ul>${rows}</ul></main><div><div><p>g</p></div></div>`,
      'text/html'
    )
    page.querySelector('i')!.id = 'a "quoted" one'
    const elements = [...page.querySelectorAll('*')]
    expect(elements).toHaveLength(20)
    const found = elements.map(element => page.querySelector(placeOf(element)))
    expect(elements.filter((element, index) => found[index] !== element)).toEqual([])
  })

  test('each path finds its element, whatever the elements and their IDs are named', () => {
    const page = new DOMParser().parseFromString('<main></main>', 'text/html')
    const names = ['o:p', 'my-app.v2', 'a@b', 'a+b', 'a[b]', 'a"b', "a'b", 'a$b', 'a-é']
    const ids = ['a b', 'a\nb', 'a\r\n', '\t', 'a\\', '\\"', '"]', 'a\u007Fb', '\u001F1', '😀']
    page.body.firstElementChild!.innerHTML = names.map(name => `<${name}></${name}>`).join('')
    page.body.append(...ids.map(id => Object.assign(page.createElement('p'), { id })))
    const elements = [...page.body.firstElementChild!.children, ...page.querySelectorAll('p')]
    expect(elements.map(({ localName, id }) => (id === '' ? localName : id))).toEqual([
      ...names,
      ...ids
    ])
    const found = elements.map(element => page.querySelector(placeOf(element)))
    expect(elements.filter((element, index) => found[index] !== element)).toEqual([])
  })

  test('an element in a shadow root is named through the element the root is on', () => {
    const page = new DOMParser().parseFromString('<main><div id="card"></div></main>', 'text/html')
    const outer = page.querySelector('#card')!.attachShadow({ mode: 'open' })
    outer.innerHTML = '<p></p><div></div>'
    const inner = outer.querySelector('div')!.attachShadow({ mode: 'open' })
    inner.innerHTML = '<b></b>'
    expect(placeOf(outer.querySelector('p')!)).toBe('div#card > #shadow-root > p')
    expect(placeOf(inner.querySelector('b')!)).toBe(
      'div#card > #shadow-root > div > #shadow-root > b'
    )
  })

  test('an element beside the body is named by the page', () => {
    const page = new DOMParser().parseFromString('<p></p>', 'text/html')
    const element = page.createElement('div')
    page.documentElement.append(element)
    expect(placeOf(element)).toBe('html > div')
  })

  test('the ID of an element in a shadow root is one of the root', () => {
    const page = new DOMParser().parseFromString('<p id="a"></p><div></div>', 'text/html')
    const root = page.querySelector('div')!.attachShadow({ mode: 'open' })
    root.innerHTML = '<b id="a"></b><b id="a"></b>'
    expect([...root.children].map(placeOf)).toEqual([
      'body > div > #shadow-root > b#a',
      'body > div > #shadow-root > b:nth-of-type(2)'
    ])
  })

  test('an ID is found whatever a page names its own things', () => {
    const element = document.createElement('p')
    element.id = 'status'
    const form = document.createElement('form')
    form.name = 'getElementById'
    form.append(element)
    document.body.append(form)
    try {
      expect(Reflect.get(document, 'getElementById')).toBe(form)
      expect(placeOf(element)).toBe('p#status')
    } finally {
      form.remove()
    }
  })

  test('an element in no page is named by the elements it is in', () => {
    const list = document.createElement('ul')
    list.innerHTML = '<li></li><li id="a"></li>'
    expect(placeOf(list.children[1])).toBe('ul > li:nth-of-type(2)')
  })
})

describe('kindOf', () => {
  /**
   * The kind of place a text of the element with the class `at` is in.
   *
   * @param html - The source of the page that holds it.
   * @param attribute - The attribute that holds the text, if one does.
   * @returns The kind.
   */
  function kind(html: string, attribute: string | null = null): string {
    return kindOf(shownOn(elementOf(html), 'Saved', attribute))
  }

  test('the elements of one kind are those of the same names in the same elements', () => {
    const rows = '<tr><td></td><td class="at"></td></tr>'
    const cell = 'body > table > tbody > tr > td'
    expect(kind(`<table>${rows}</table>`)).toBe(cell)
    expect(kind(`<table><tr></tr>${rows}<tr></tr></table>`)).toBe(cell)
    expect(kind('<ul><li class="at"></li></ul>')).toBe('body > ul > li')
  })

  test('an ID makes no kind of its own, as those of the rows of a list would', () => {
    const list = '<ul id="inbox"><li id="user-ada" class="at"></li></ul>'
    expect(kind(list)).toBe('body > ul > li')
  })

  test('a form is of the kind of its name, whatever its fields are named', () => {
    const field = '<input name="localName">'
    expect(kind(`<form>${field}<b class="at"></b></form>`)).toBe('body > form > b')
  })

  test('the texts of an attribute are of a kind of their own', () => {
    expect(kind('<b class="at"></b>', 'title')).toBe('body > b  (title)')
  })

  test('an element in a shadow root is of the kind of the one the root is on', () => {
    const kindIn = (html: string): string => {
      const root = elementOf(html).attachShadow({ mode: 'open' })
      root.innerHTML = '<b></b><b></b>'
      const [, element] = root.querySelectorAll('b')
      return kindOf(shownOn(element))
    }
    const kinds = ['<p></p><p class="at"></p>', '<p id="row-2" class="at"></p>'].map(kindIn)
    expect(kinds).toEqual(Array.from({ length: 2 }, () => 'body > p > #shadow-root > b'))
  })
})
