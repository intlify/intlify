import { describe, expect, test, vi } from 'vite-plus/test'

import cases from '../../../../crates/intlify_authoring_js/fixtures/told-attributes.json' with { type: 'json' }
import { hasLetter, shownIn, shownNow, toldBy } from '../../src/shown.ts'

import type { Shown } from '../../src/shown.ts'

/**
 * A page of its own that holds `html`.
 *
 * @param html - The page's source.
 * @returns The page.
 */
function pageOf(html: string): Document {
  return new DOMParser().parseFromString(html, 'text/html')
}

/**
 * The texts of `shown`, each attribute's after its name.
 *
 * @param shown - What was read.
 * @returns The texts.
 */
function textsOf(shown: readonly Shown[]): string[] {
  return shown.map(({ text, attribute }) => (attribute === null ? text : `${attribute}: ${text}`))
}

/**
 * The first element of `page` that `selector` names.
 *
 * @param page - The page.
 * @param selector - The selector.
 * @returns The element.
 */
function at(page: Document, selector: string): Element {
  const found = page.querySelector(selector)
  if (found === null) {
    throw new Error(`no ${selector}`)
  }
  return found
}

/**
 * A text of an element's own, as it is read.
 *
 * @param element - The element.
 * @param text - The text.
 * @param index - Which node of the element holds it.
 * @returns The text, with where it is.
 */
function own(element: Element, text: string, index = 0): Shown {
  return { text, element, attribute: null, node: element.childNodes[index] }
}

/**
 * A text of an attribute, as it is read.
 *
 * @param element - The element.
 * @param text - The text.
 * @param attribute - The attribute.
 * @returns The text, with where it is.
 */
function told(element: Element, text: string, attribute: string): Shown {
  return { text, element, attribute, node: element }
}

describe('hasLetter', () => {
  test.each(['Save', '保存', 'é', '3 件', '𠮷'])('%s holds a letter', text => {
    expect(hasLetter(text)).toBe(true)
  })

  test.each(['', ' ', '12:30', '×', '…', '😀', '$5.00'])('%s holds none', text => {
    expect(hasLetter(text)).toBe(false)
  })
})

describe('shownIn', () => {
  test.each(cases)('agrees with the workflow on $html', ({ html, told }) => {
    expect(shownIn(pageOf(html)).map(({ text }) => text)).toEqual(told === null ? [] : [told])
  })

  test('the text of each element is given with the element that holds it, in the order of the page', () => {
    const page = pageOf('<title>Inbox</title><main>All <b>new</b> mail</main><p>Old</p>')
    expect(shownIn(page)).toEqual([
      own(at(page, 'title'), 'Inbox'),
      own(at(page, 'main'), 'All '),
      own(at(page, 'b'), 'new'),
      own(at(page, 'main'), ' mail', 2),
      own(at(page, 'p'), 'Old')
    ])
  })

  test('a text nested deeper than calls can be is read', () => {
    const page = pageOf('')
    let inner: HTMLElement = page.body
    for (let depth = 0; depth < 20_000; depth++) {
      const element = page.createElement('div')
      inner.append(element)
      inner = element
    }
    inner.append('Saved')
    const [{ text, element }, ...others] = shownIn(page)
    expect([text, others.length]).toEqual(['Saved', 0])
    expect(element).toBe(inner)
  })

  test('each of more nodes than a call can be given is read', () => {
    const page = pageOf('')
    page.body.append(page.createElement('main'))
    for (let index = 0; index < 300_000; index++) {
      page.body.firstElementChild!.append(new Text(index % 1000 === 0 ? 'Row' : '12'))
    }
    expect(shownIn(page)).toHaveLength(300)
  })

  test('an element is told of before what it holds', () => {
    const page = pageOf('<button title="Close it" aria-label="Close">Now</button>')
    const button = at(page, 'button')
    expect(shownIn(page)).toEqual([
      told(button, 'Close it', 'title'),
      told(button, 'Close', 'aria-label'),
      own(button, 'Now')
    ])
  })

  test('a run without a letter is no text', () => {
    expect(shownIn(pageOf('<p>12:30</p>\n<button>×</button><p title="…">\n</p>'))).toEqual([])
  })

  test.each([
    '<noscript>Turn on scripts</noscript>',
    '<iframe>Turn on frames</iframe>',
    '<noframes>Turn on frames</noframes>',
    '<noembed>Get the plug-in</noembed>',
    '<script>const text = "Code"</script>',
    '<style>p { content: "Styled" }</style>',
    '<textarea>Typed</textarea>',
    '<svg><metadata>image/svg+xml</metadata></svg>',
    '<math><semantics><annotation encoding="application/x-tex">x^2</annotation></semantics></math>',
    '<math><semantics><annotation-xml encoding="text/html"><b>two</b></annotation-xml></semantics></math>',
    '<vite-error-overlay>Failed</vite-error-overlay>',
    '<vite-plugin-checker-overlay>No problems</vite-plugin-checker-overlay>'
  ])('what %s holds is no text of the page', html => {
    expect(shownIn(pageOf(`<main>${html}</main>`))).toEqual([])
  })

  test('what a page shows only without scripts is no text of it, read as markup or not', () => {
    const element = document.createElement('noscript')
    element.textContent = 'Turn on scripts'
    expect(shownIn(element)).toEqual([])
  })

  test.each([
    'contenteditable',
    'contenteditable="true"',
    'contenteditable="TRUE"',
    'contenteditable="plaintext-only"'
  ])('what an element with %s holds is what the reader writes', attribute => {
    const page = pageOf(`<div ${attribute} aria-label="Note">Draft <b title="Bold">text</b></div>`)
    expect(textsOf(shownIn(page))).toEqual(['aria-label: Note'])
  })

  test('what an element that is not edited holds is read', () => {
    expect(textsOf(shownIn(pageOf('<div contenteditable="false">Help</div>')))).toEqual(['Help'])
  })

  test('an element marked translate="no" keeps its attributes and all it holds', () => {
    const page = pageOf('<nav translate="NO" title="Languages"><b title="Nihongo">日本語</b></nav>')
    expect(shownIn(page)).toEqual([])
  })

  test('an element that says yes in one marked no is read', () => {
    const page = pageOf(
      '<nav translate="no">日本語<b translate="yes" title="Pick one">Languages <i>here</i></b><b translate>Help</b></nav>'
    )
    expect(textsOf(shownIn(page))).toEqual(['title: Pick one', 'Languages ', 'here', 'Help'])
  })

  test('another value of translate leaves it to the element it is in', () => {
    const page = pageOf(
      '<p translate="maybe">Inbox</p><div translate="no"><p translate="maybe">Acme</p></div>'
    )
    expect(textsOf(shownIn(page))).toEqual(['Inbox'])
  })

  test('an open shadow root is read before what its element holds, and given to the caller', () => {
    const host = document.createElement('div')
    host.append('Light')
    const root = host.attachShadow({ mode: 'open' })
    root.innerHTML = 'Shadow <span>part</span>'
    const inner = root.querySelector('span')!.attachShadow({ mode: 'open' })
    inner.append('Inner')
    const onRoot = vi.fn<(root: ShadowRoot) => void>()
    const shown = shownIn(host, onRoot)
    expect(textsOf(shown)).toEqual(['Shadow ', 'Inner', 'part', 'Light'])
    // A shadow root is no element: the one it is on holds its text.
    expect(shown[0].element).toBe(host)
    expect(onRoot.mock.calls).toEqual([[root], [inner]])
  })

  test('an element keeps its shadow root as written, too', () => {
    const host = document.createElement('div')
    host.attachShadow({ mode: 'open' }).innerHTML = 'Acme <b translate="yes">Help</b>'
    host.setAttribute('translate', 'no')
    expect(textsOf(shownIn(host))).toEqual(['Help'])
  })

  test('a text alone is read with what is around it', () => {
    const page = pageOf('<p>Inbox</p><p translate="no">Acme</p><p contenteditable>Draft</p>')
    const [read, kept, edited] = [...page.querySelectorAll('p')].map(
      ({ firstChild }) => firstChild!
    )
    expect(textsOf(shownIn(read))).toEqual(['Inbox'])
    expect(shownIn(kept)).toEqual([])
    expect(shownIn(edited)).toEqual([])
  })

  test('the nearest element that says so decides for an element alone', () => {
    const page = pageOf(
      '<div translate="no"><div translate="yes"><b id="a">Help</b></div><b id="b">Acme</b></div>'
    )
    expect(textsOf(shownIn(at(page, '#a')))).toEqual(['Help'])
    expect(shownIn(at(page, '#b'))).toEqual([])
  })

  test('an element that says yes in one that is not read is not read', () => {
    const page = pageOf('<div contenteditable><b translate="yes">Draft</b></div>')
    expect(shownIn(at(page, 'b'))).toEqual([])
  })

  test('a node in a shadow root is read with what is around its element', () => {
    const page = pageOf('<div translate="no"><p></p></div>')
    const root = at(page, 'p').attachShadow({ mode: 'open' })
    root.innerHTML = '<b>Acme</b>'
    expect(shownIn(root)).toEqual([])
    expect(shownIn(root.firstChild!)).toEqual([])
    at(page, 'div').removeAttribute('translate')
    expect(textsOf(shownIn(root.firstChild!))).toEqual(['Acme'])
  })

  test('a text in no element has none to be named by', () => {
    const fragment = document.createDocumentFragment()
    fragment.append('Inbox', document.createElement('p'))
    fragment.querySelector('p')!.append('All mail')
    expect(textsOf(shownIn(fragment))).toEqual(['All mail'])
    expect(shownIn(fragment.firstChild!)).toEqual([])
    expect(shownIn(document.createTextNode('Inbox'))).toEqual([])
  })

  test.each([
    'childNodes',
    'firstChild',
    'getAttribute',
    'getRootNode',
    'host',
    'id',
    'lastChild',
    'localName',
    'nextSibling',
    'nodeType',
    'nodeValue',
    'ownerDocument',
    'parentElement',
    'parentNode',
    'previousSibling',
    'shadowRoot',
    'title',
    'translate'
  ])('a form with a field named %s is read as any other element', name => {
    const field = `<input name="${name}">`
    // At each end of its form, so that a walk from either has nothing to go on to from it.
    for (const [first, last] of [
      ['', field],
      [field, '']
    ]) {
      const page = pageOf(
        `<form title="Search the inbox">${first}Find <b>it</b>${last}</form><form translate="no" title="Acme">${first}Acme${last}</form><p>After</p>`
      )
      const onRoot = vi.fn<(root: ShadowRoot) => void>()
      expect(textsOf(shownIn(page, onRoot))).toEqual([
        'title: Search the inbox',
        'Find ',
        'it',
        'After'
      ])
      expect(onRoot).not.toHaveBeenCalled()
      // From what is in it, too.
      expect(textsOf(shownIn(at(page, 'b')))).toEqual(['it'])
    }
  })

  test('a page with an image named as one of its own properties is read', () => {
    const page = pageOf('<img name="firstChild"><img name="nodeType"><p>Inbox</p>')
    expect(textsOf(shownIn(page))).toEqual(['Inbox'])
  })

  test('a node that was read is not read again, on its own or in another', () => {
    const page = pageOf('<main>Inbox <b title="Hint">new</b></main>')
    const done = new Set<Node>()
    const onRoot = vi.fn<(root: ShadowRoot) => void>()
    expect(textsOf(shownIn(at(page, 'b'), onRoot, done))).toEqual(['title: Hint', 'new'])
    expect(textsOf(shownIn(at(page, 'main'), onRoot, done))).toEqual(['Inbox '])
    expect(shownIn(at(page, 'b').firstChild!, onRoot, done)).toEqual([])
    expect(shownIn(at(page, 'main'), onRoot, done)).toEqual([])
  })

  test('a shadow root that was read is not read again', () => {
    const host = document.createElement('div')
    const root = host.attachShadow({ mode: 'open' })
    root.append('Plan')
    const done = new Set<Node>()
    const onRoot = vi.fn<(root: ShadowRoot) => void>()
    expect(textsOf(shownIn(root, onRoot, done))).toEqual(['Plan'])
    expect(shownIn(host, onRoot, done)).toEqual([])
  })
})

describe('shownNow', () => {
  /**
   * What each text of a page is once something was done to it.
   *
   * @param act - What is done to the page.
   * @returns The texts, each attribute's after its name.
   */
  function after(act: (page: Document) => void): string[] {
    const page = pageOf('<main><p title="Hint">Saved</p></main>')
    const shown = shownIn(page)
    act(page)
    return textsOf(shown.flatMap(one => shownNow(one) ?? []))
  }

  test('a text is given as the page holds it now', () => {
    const page = pageOf('<p title="Hint">Saved</p>')
    const [hint, saved] = shownIn(page)
    const p = at(page, 'p')
    p.setAttribute('title', 'Help')
    p.firstChild!.nodeValue = 'Sent'
    expect([hint, saved].map(shownNow)).toEqual([told(p, 'Help', 'title'), own(p, 'Sent')])
  })

  test('one is where its node is, wherever that was put', () => {
    const page = pageOf('<p>Saved</p><b></b>')
    const [saved] = shownIn(page)
    at(page, 'b').append(at(page, 'p').firstChild!)
    expect(shownNow(saved)).toEqual(own(at(page, 'b'), 'Saved'))
  })

  test.each<{ what: string; act: (page: Document) => void; left: string[] }>([
    { what: 'is as it was', act: () => {}, left: ['title: Hint', 'Saved'] },
    { what: 'is gone', act: page => at(page, 'main').remove(), left: [] },
    {
      what: 'holds no letter any more',
      act: page => {
        at(page, 'p').textContent = '12'
        at(page, 'p').removeAttribute('title')
      },
      left: []
    },
    {
      what: 'is in an element marked as written now',
      act: page => at(page, 'main').setAttribute('translate', 'no'),
      left: []
    },
    {
      what: 'is in an element the reader edits now',
      act: page => at(page, 'main').setAttribute('contenteditable', ''),
      left: []
    }
  ])('what is left of a text that $what', ({ act, left }) => {
    expect(after(act)).toEqual(left)
  })
})

describe('toldBy', () => {
  test('an attribute a reader is told is given with its element', () => {
    const button = at(pageOf('<button title="Close it"></button>'), 'button')
    expect(toldBy(button, 'title')).toEqual(told(button, 'Close it', 'title'))
  })

  test.each([
    {
      html: '<p id="a" value="Kept"></p>',
      attribute: 'value',
      why: 'one HTML does not list for it'
    },
    { html: '<p id="a" title="×"></p>', attribute: 'title', why: 'one without a letter' },
    { html: '<p id="a"></p>', attribute: 'title', why: 'one that was taken away' },
    {
      html: '<p id="a" translate="no" title="Acme"></p>',
      attribute: 'title',
      why: 'one of an element marked no'
    },
    {
      html: '<nav translate="no"><p id="a" title="Acme"></p></nav>',
      attribute: 'title',
      why: 'one in an element marked no'
    },
    {
      html: '<div contenteditable><p id="a" title="Draft"></p></div>',
      attribute: 'title',
      why: 'one in what the reader edits'
    }
  ])('nothing is told by $why', ({ html, attribute }) => {
    expect(toldBy(at(pageOf(html), '#a'), attribute)).toBeUndefined()
  })

  test.each([
    '5 < 6 for all',
    'Press <Enter> to go on',
    '<Previous',
    'price<budget',
    'Rows where a <b and c ='
  ])('one that holds the sign a tag starts with is told: %s', text => {
    const element = at(pageOf('<p id="a"></p>'), '#a')
    element.setAttribute('title', text)
    expect(toldBy(element, 'title')?.text).toBe(text)
  })

  test('an element that says yes in one marked no is told of', () => {
    const page = pageOf('<nav translate="no"><b translate="yes" title="Pick one"></b></nav>')
    expect(toldBy(at(page, 'b'), 'title')?.text).toBe('Pick one')
  })

  test('an element that is not read is still told of', () => {
    const page = pageOf('<textarea placeholder="Note"></textarea>')
    expect(toldBy(at(page, 'textarea'), 'placeholder')?.text).toBe('Note')
  })
})
