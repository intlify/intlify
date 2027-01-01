import { afterEach, beforeEach, describe, expect, test, vi } from 'vite-plus/test'

import { checkPage, passPage } from '../../src/page.ts'
import { hasPassed, isRecording, kept, recorded } from '../../src/passed.ts'
import { said } from '../../src/report.ts'
import { RECENT } from '../../src/texts.ts'

import type { UnlocalizedText } from '../../src/report.ts'

// Before the module reads its first element, since it holds what it reads one by.
const getAttribute = vi.spyOn(Element.prototype, 'getAttribute')
const previousSibling = vi.spyOn(Node.prototype, 'previousSibling', 'get')
const { title } = document
const warn = vi.spyOn(console, 'warn')
let main: HTMLElement
let stop = (): void => {}

/** How long a text is on the page before it is reported, in milliseconds. */
const MOMENT = 250

/** Forget what passed on this page, as a page that loads again does. */
function forget(): void {
  Reflect.deleteProperty(globalThis, Symbol.for('intlify.passed'))
}

/**
 * What the page's console was given until some time has passed, and forget
 * it.
 *
 * @param time - The time, in milliseconds: that after which what a test put in the page is reported, unless it is given.
 * @returns The messages.
 */
async function warned(time = MOMENT): Promise<unknown[][]> {
  await vi.advanceTimersByTimeAsync(time)
  const calls = [...warn.mock.calls]
  warn.mockClear()
  return calls
}

/**
 * A word that is another one for each number, since a number is no part of
 * what a text is known by.
 *
 * @param index - The number.
 * @returns The word.
 */
function wordOf(index: number): string {
  return Array.from(index.toString(26), digit =>
    String.fromCodePoint(97 + Number.parseInt(digit, 26))
  ).join('')
}

/** What attaches a shadow root to an element of this page. */
const attaching = {
  get now(): unknown {
    return Object.getOwnPropertyDescriptor(Element.prototype, 'attachShadow')?.value
  },
  set now(value: unknown) {
    Reflect.set(Element.prototype, 'attachShadow', value)
  }
}

/**
 * The message about `texts` of this page.
 *
 * @param texts - The texts.
 * @returns What the console is given.
 */
function about(...texts: UnlocalizedText[]): unknown[] {
  const lang = document.documentElement.lang
  return [`[intlify] ${said({ page: location.pathname, lang, texts })}`]
}

beforeEach(() => {
  vi.useFakeTimers()
  forget()
  // The title of the page the tests run on is not theirs.
  document.title = ''
  main = document.createElement('main')
  document.body.append(main)
  warn.mockReset()
})

afterEach(() => {
  stop()
  main.remove()
  document.title = title
  document.documentElement.removeAttribute('lang')
  forget()
  vi.useRealTimers()
})

describe('passPage', () => {
  test('each text the page holds passes for good, and what comes after does not', () => {
    main.innerHTML = '<h1 title="Hint">Tests</h1>'
    document.title = 'Test runner'
    const root = main.querySelector('h1')!.attachShadow({ mode: 'open' })
    root.innerHTML = '<p>Ready</p>'
    const roots: ShadowRoot[] = []
    passPage(found => {
      roots.push(found)
    })
    expect(roots).toEqual([root])
    for (let index = 0; index < 2 * RECENT; index++) {
      kept(`Row ${index}`)
    }
    const shown = ['Tests', 'Hint', 'Test runner', 'Ready', 'Row 0', 'Inbox']
    expect(shown.filter(text => !hasPassed(text))).toEqual(['Row 0', 'Inbox'])
  })

  test('a page without a text has a record too, for a test to ask', () => {
    passPage()
    expect(isRecording()).toBe(true)
  })
})

describe('checkPage', () => {
  test('a page that is checked has a record, whether it shows a text or not', async () => {
    expect(isRecording()).toBe(false)
    stop = checkPage(true)
    expect(isRecording()).toBe(true)
    expect(await warned()).toEqual([])
  })

  test("the text the project's page holds when it starts is reported at once", () => {
    document.documentElement.lang = 'ja'
    main.innerHTML = '<h1 title="Hint">Inbox</h1>'
    stop = checkPage(true)
    expect(warn.mock.calls).toEqual([
      about(
        { text: 'Hint', element: 'body > main > h1', attribute: 'title' },
        { text: 'Inbox', element: 'body > main > h1', attribute: null }
      )
    ])
  })

  test('the text another page holds when it starts is not, and what comes after is', async () => {
    main.innerHTML = '<h1>Tests</h1>'
    stop = checkPage(false)
    expect(await warned()).toEqual([])
    main.append('Inbox')
    expect(await warned()).toEqual([
      about({ text: 'Inbox', element: 'body > main', attribute: null })
    ])
    main.innerHTML = '<h2>Tests</h2>'
    expect(await warned()).toEqual([])
  })

  test('a page whose text all passed is reported nothing of', async () => {
    main.append(kept('Ada'))
    stop = checkPage(true)
    main.append(kept('Bea'))
    main.title = kept('Cleo')
    document.title = kept('Dan')
    expect(await warned()).toEqual([])
  })

  test('what is put off is not reported, where the page shows it as it is written', async () => {
    main.innerHTML = '<h1>Inbox</h1>'
    stop = checkPage(true, ['Inbox', 'Open ', ' items', 'Rename', 'Q&amp;A', 'Loading'])
    expect(warn).not.toHaveBeenCalled()
    // Around a number, in markup, and as a part of a text that Intlify wrote.
    main.innerHTML = `<p>Open 3 items</p><b title="Q&amp;A">Rename</b><i>${kept('Ada')} Loading</i>`
    expect(await warned()).toEqual([])
  })

  test('what is not put off is reported beside what is, as is a text that shows a value', async () => {
    stop = checkPage(true, ['Inbox', 'Dear '])
    main.innerHTML = '<h1>Inbox</h1><p>Dear Ada</p><p>Inbox zero</p>'
    expect(await warned()).toEqual([
      about(
        { text: 'Dear Ada', element: 'body > main > p:nth-of-type(1)', attribute: null },
        { text: 'Inbox zero', element: 'body > main > p:nth-of-type(2)', attribute: null }
      )
    ])
  })

  test('the text of an element added later is reported', async () => {
    stop = checkPage(true)
    main.innerHTML = '<ul><li>One</li><li aria-label="Second">Two</li></ul>'
    expect(await warned()).toEqual([
      about(
        { text: 'One', element: 'body > main > ul > li:nth-of-type(1)', attribute: null },
        {
          text: 'Second',
          element: 'body > main > ul > li:nth-of-type(2)',
          attribute: 'aria-label'
        },
        { text: 'Two', element: 'body > main > ul > li:nth-of-type(2)', attribute: null }
      )
    ])
  })

  test('a text that changes in its node is reported', async () => {
    main.append(kept('Ada'))
    stop = checkPage(true)
    main.firstChild!.nodeValue = 'Saved'
    expect(await warned()).toEqual([
      about({ text: 'Saved', element: 'body > main', attribute: null })
    ])
  })

  test('an attribute that changes is reported, when a reader is told it', async () => {
    stop = checkPage(true)
    main.title = 'Hint'
    main.className = 'open'
    main.dataset.state = 'Open'
    main.setAttribute('value', 'Kept')
    expect(await warned()).toEqual([
      about({ text: 'Hint', element: 'body > main', attribute: 'title' })
    ])
  })

  test.each([
    { html: '<input>', attribute: 'placeholder', element: 'input' },
    { html: '<input type="submit">', attribute: 'value', element: 'input' },
    { html: '<img>', attribute: 'alt', element: 'img' },
    { html: '<meta name="description">', attribute: 'content', element: 'meta' },
    { html: '<b></b>', attribute: 'aria-valuetext', element: 'b' }
  ])('$attribute of $html is read as it changes', async ({ html, attribute, element }) => {
    main.innerHTML = html
    stop = checkPage(true)
    main.firstElementChild!.setAttribute(attribute, 'Search')
    expect(await warned()).toEqual([
      about({ text: 'Search', element: `body > main > ${element}`, attribute })
    ])
  })

  test('the title of the page is read as it changes', async () => {
    stop = checkPage(true)
    document.title = 'Inbox (3)'
    expect(await warned()).toEqual([
      about({ text: 'Inbox (3)', element: 'head > title', attribute: null })
    ])
  })

  test('a text that is gone before the page shows it is not reported', async () => {
    stop = checkPage(true)
    const status = document.createElement('p')
    status.textContent = 'Loading'
    main.append(status)
    status.title = 'Wait'
    status.firstChild!.nodeValue = 'Still loading'
    status.remove()
    expect(await warned()).toEqual([])
  })

  test('what stays as written on purpose, or is the reader’s, is not reported', async () => {
    stop = checkPage(true)
    main.innerHTML =
      '<b translate="no" title="Acme Inc.">Acme</b><div contenteditable>Draft</div><textarea>Note</textarea>'
    main.querySelector('b')!.append(' Mail')
    main.querySelector('b')!.title = 'Acme Mail'
    main.querySelector('div')!.append(' text')
    expect(await warned()).toEqual([])
  })

  test('a text is reported once, whatever numbers are in it', async () => {
    stop = checkPage(true)
    main.innerHTML = '<p>Saved 3 of 10</p><p>Saved 4 of 10</p>'
    expect(await warned()).toEqual([
      about({ text: 'Saved 3 of 10', element: 'body > main > p:nth-of-type(1)', attribute: null })
    ])
    main.innerHTML = '<p>Saved 5 of 10</p><p>Failed 5 of 10</p>'
    expect(await warned()).toEqual([
      about({ text: 'Failed 5 of 10', element: 'body > main > p:nth-of-type(2)', attribute: null })
    ])
  })

  describe('a text that comes while the page runs', () => {
    const words = 'At 12.50 a month, the payment was declined, so nothing was charged'.split(' ')

    test('is reported once it has been there for a moment', async () => {
      stop = checkPage(true)
      main.textContent = 'Saved'
      expect(await warned(MOMENT - 1)).toEqual([])
      expect(await warned(1)).toEqual([
        about({ text: 'Saved', element: 'body > main', attribute: null })
      ])
      expect(await warned()).toEqual([])
    })

    test('is not once another is in its place, which is', async () => {
      stop = checkPage(true)
      main.textContent = 'Loading'
      expect(await warned(MOMENT - 1)).toEqual([])
      main.textContent = 'Boats'
      expect(await warned(MOMENT - 1)).toEqual([])
      expect(await warned(1)).toEqual([
        about({ text: 'Boats', element: 'body > main', attribute: null })
      ])
    })

    test.each<{ where: string; show: (text: string) => void; element: string; end?: string }>([
      {
        where: 'in its node',
        show: text => {
          const node = main.firstChild ?? main.appendChild(new Text())
          node.nodeValue = text
        },
        element: 'body > main'
      },
      {
        where: 'as it is drawn again',
        show: text => {
          main.innerHTML = `<p>${text}</p>`
        },
        element: 'body > main > p'
      },
      {
        where: 'before a cursor',
        show: text => {
          main.textContent = `${text}▋`
        },
        element: 'body > main',
        end: '▋'
      }
    ])('and grows $where is reported when it stops', async ({ show, element, end = '' }) => {
      stop = checkPage(true)
      for (const [index] of words.entries()) {
        show(words.slice(0, index + 1).join(' '))
        await vi.advanceTimersByTimeAsync(100)
      }
      expect(await warned()).toEqual([
        about({ text: `${words.join(' ')}${end}`, element, attribute: null })
      ])
    })

    test('and grows is reported each time it stops for a moment', async () => {
      stop = checkPage(true)
      for (const text of ['Harbor', 'Harbor – loading', 'Harbor – loading failed']) {
        main.textContent = text
        expect(await warned()).toEqual([about({ text, element: 'body > main', attribute: null })])
      }
    })

    test.each([
      {
        where: 'in its element',
        put: (text: string) => {
          main.textContent = text
        },
        element: 'body > main'
      },
      {
        where: 'drawn again',
        put: (text: string) => {
          main.innerHTML = `<h1>${text}</h1>`
        },
        element: 'body > main > h1'
      }
    ])(
      'is reported beside the start of it that the page held, $where',
      async ({ put, element }) => {
        const texts = ['Harbor', 'Harbor is closed on Monday']
        put(texts[0])
        stop = checkPage(true)
        put(texts[1])
        expect(await warned()).toEqual(texts.map(text => about({ text, element, attribute: null })))
      }
    )

    test('is there since it was first, however often it is drawn again', async () => {
      stop = checkPage(true)
      for (let count = 0; count < 5; count++) {
        main.innerHTML = `<p>${count} boats are free</p>`
        await vi.advanceTimersByTimeAsync(MOMENT / 5)
      }
      expect(await warned(0)).toEqual([
        about({ text: '4 boats are free', element: 'body > main > p', attribute: null })
      ])
    })

    test('is there since it was first, though it is cleared before it is drawn again', async () => {
      stop = checkPage(true)
      for (let count = 0; count < 5; count++) {
        main.innerHTML = ''
        // As the check reads the page before the application has what it draws.
        await vi.advanceTimersByTimeAsync(0)
        main.innerHTML = '<p>Boats</p>'
        await vi.advanceTimersByTimeAsync(MOMENT / 5)
      }
      expect(await warned(0)).toEqual([
        about({ text: 'Boats', element: 'body > main > p', attribute: null })
      ])
    })

    test('is reported a moment after it came, whatever comes after it', async () => {
      main.innerHTML = '<p></p><p></p><p></p>'
      const start = performance.now()
      const times: number[] = []
      warn.mockImplementation(() => void times.push(performance.now() - start))
      stop = checkPage(true)
      const texts = ['Saving', 'Saved', 'Sent']
      for (const [index, text] of texts.entries()) {
        main.children[index].textContent = text
        await vi.advanceTimersByTimeAsync(100)
      }
      expect(await warned()).toEqual(
        texts.map((text, index) =>
          about({ text, element: `body > main > p:nth-of-type(${index + 1})`, attribute: null })
        )
      )
      expect(times).toEqual([MOMENT, MOMENT + 100, MOMENT + 200])
    })

    test('is not reported once the check has ended', async () => {
      stop = checkPage(true)
      main.textContent = 'Saved'
      expect(await warned(MOMENT / 2)).toEqual([])
      stop()
      expect(await warned()).toEqual([])
    })

    test('is reported where it is by then, in one of its places that still shows it', async () => {
      stop = checkPage(true)
      main.innerHTML = '<p>Saved</p><b>Saved</b><b title="Saved"></b>'
      expect(await warned(100)).toEqual([])
      main.querySelector('p')!.remove()
      main.prepend(document.createElement('b'))
      expect(await warned()).toEqual([
        about({ text: 'Saved', element: 'body > main > b:nth-of-type(2)', attribute: null })
      ])
    })

    test.each<{ change: string; act: () => void }>([
      { change: 'passes', act: () => void ['Inbox', 'Hint'].map(text => kept(text)) },
      { change: 'is marked as written', act: () => main.setAttribute('translate', 'no') },
      { change: 'is gone from the page', act: () => main.remove() },
      {
        change: 'is another one',
        act: () => {
          main.title = '12'
          main.firstChild!.nodeValue = '34'
        }
      }
    ])('is not reported when it $change by then', async ({ act }) => {
      stop = checkPage(true)
      main.title = 'Hint'
      main.textContent = 'Inbox'
      expect(await warned(MOMENT - 1)).toEqual([])
      act()
      expect(await warned()).toEqual([])
    })

    describe('that is gone once a script has kept the page busy', () => {
      const now = performance.now.bind(performance)
      let busy = 0

      beforeEach(() => {
        busy = 0
        // The time goes by, and no timer runs in it.
        const clock = vi.spyOn(performance, 'now').mockImplementation(() => now() + busy)
        stop = checkPage(true)
        return () => {
          clock.mockRestore()
        }
      })

      // Nothing tells when in that time it went.
      test.each<{ change: string; act: () => void }>([
        { change: 'another took its place', act: () => (main.textContent = kept('Exported')) },
        {
          change: 'its parts were marked as written',
          act: () => {
            main.setAttribute('translate', 'no')
            main.innerHTML = '<b>Export</b>ing'
          }
        },
        {
          change: 'the reader edits it now',
          act: () => {
            main.setAttribute('contenteditable', '')
            main.innerHTML = '<div>Exporting</div>'
          }
        }
      ])('is not reported, as when $change', async ({ act }) => {
        main.innerHTML = '<p>Exporting</p>'
        expect(await warned(0)).toEqual([])
        busy = 2000
        act()
        expect(await warned()).toEqual([])
      })
    })

    test('is reported as the page is left, however short it is there', async () => {
      stop = checkPage(true)
      main.textContent = 'Saved'
      expect(await warned(1)).toEqual([])
      globalThis.dispatchEvent(new Event('pagehide'))
      expect(await warned(0)).toEqual([
        about({ text: 'Saved', element: 'body > main', attribute: null })
      ])
      expect(await warned()).toEqual([])
    })

    test('is told from one that starts the same by its end', async () => {
      const name = 'Harbor Coffee Roasters and Boat Rental Limited'
      stop = checkPage(true)
      for (const text of [name, `${name} is closed today`]) {
        main.textContent = text
        expect(await warned()).toEqual([about({ text, element: 'body > main', attribute: null })])
      }
    })

    test('is the same one where a report shows the same of it', async () => {
      stop = checkPage(true)
      const texts = ['Ada', 'Bob'].map(
        name => `This booking was made for the guest ${name} by the harbor master`
      )
      main.innerHTML = `<p>${texts.join('</p><p>')}</p>`
      expect(await warned()).toEqual([
        about({ text: texts[0], element: 'body > main > p:nth-of-type(1)', attribute: null })
      ])
    })

    test('and is as long as a log is the same one as it goes on', async () => {
      stop = checkPage(true)
      let log = 'The harbor opens at nine and closes at six. '.repeat(10)
      main.textContent = log
      expect(await warned()).toHaveLength(1)
      log += 'It is closed on Monday.'
      main.textContent = log
      expect(await warned()).toEqual([])
    })
  })

  test.each([
    { where: 'a sign that may start a tag', html: '<p>Your order has shipped<' },
    { where: 'an end tag', html: '<p>Your order has shipped</' },
    { where: 'a table after a text', html: 'Your orders:<table><tr><td>Shipped</td></' },
    { where: 'a tag', html: '<p>Read <a title="Open the file" href="/fi' },
    { where: 'a value', html: '<p>Read <a title="Open the fi' },
    { where: 'a value before its first letter', html: '<p>Read <a title="' },
    { where: 'a value after what ends a tag', html: '<b title="Copy it" class="flex [&>' },
    { where: 'the tag of a frame', html: '<p>See the film: <iframe src="/film"' },
    { where: 'a frame', html: '<p>See the film: <iframe src="/film">' },
    { where: 'the title of a document', html: '<!doctype html><head><title>Weather in Par' },
    { where: 'the end tag of that', html: '<!doctype html><head><title>Weather in Paris</ti' }
  ])(
    'HTML kept as written that stops in $where, before some of the page, is not',
    async ({ html }) => {
      stop = checkPage(true)
      main.innerHTML = `${kept(html)}<span class="cursor">▋</span><b title="${kept('Copy')}"></b>`
      expect(await warned()).toEqual([])
      main.innerHTML = `<div>${kept(html)}</div>`
      expect(await warned()).toEqual([])
      main.innerHTML = `${kept(html)} ▋`
      expect(await warned()).toEqual([])
      main.innerHTML = kept(html)
      expect(await warned()).toEqual([])
    }
  )

  test('a value that has what a tag starts with is, where no HTML stopped in one', async () => {
    stop = checkPage(true)
    main.innerHTML = kept('<p>Read <a title="Open the file" href="/file">it</a></p>')
    main.title = '<Previous'
    expect(await warned()).toEqual([
      about({ text: '<Previous', element: 'body > main', attribute: 'title' })
    ])
  })

  test('a text with a tag in it is, where a line of code that stopped in what may be one was kept', async () => {
    stop = checkPage(true)
    const code = Object.assign(document.createElement('code'), {
      textContent: kept('for (let at = 0; at<n; at++) {')
    })
    const text = 'Press <Enter> to go on'
    main.append(code, Object.assign(document.createElement('p'), { textContent: text }))
    expect(await warned()).toEqual([about({ text, element: 'body > main > p', attribute: null })])
  })

  describe('a log that is added to in its node', () => {
    const lines = Array.from({ length: 100 }, (_, index) => `Item ${index} was added\n`).join('')

    test('a line that passed is not asked for again, though it is forgotten since', async () => {
      stop = checkPage(true)
      main.textContent = kept(lines)
      expect(await warned()).toEqual([])
      for (let index = 0; index < 2 * RECENT; index++) {
        kept(`Row ${index}`)
      }
      expect(hasPassed(lines)).toBe(false)
      main.textContent = lines + kept('Done')
      expect(await warned()).toEqual([])
      main.append(Object.assign(document.createElement('p'), { textContent: lines }))
      expect(await warned()).toHaveLength(1)
    })

    test('what is added is', async () => {
      stop = checkPage(true)
      main.textContent = kept(lines)
      expect(await warned()).toEqual([])
      main.textContent = `${lines}Raw`
      expect(await warned()).toHaveLength(1)
    })

    const from = (index: number): number => lines.indexOf(`Item ${index} `)

    describe.each<{ where: string; draw: (line: string) => string }>([
      { where: 'after them', draw: line => lines + line },
      { where: 'after them, the first ones gone', draw: line => lines.slice(from(5)) + line },
      { where: 'before them', draw: line => `${line}\n${lines}` },
      { where: 'before them, no break at their end', draw: line => `${line}\n${lines.trimEnd()}` },
      {
        where: 'before them, the last ones gone',
        draw: line => `${line}\n${lines.slice(0, from(95))}`
      },
      {
        where: 'before them, the last ones and the break after them gone',
        draw: line => `${line}\n${lines.slice(0, from(95)).trimEnd()}`
      },
      { where: 'before them and after them', draw: line => `${line}\n${lines}${line}` }
    ])('of lines that passed and one $where', ({ draw }) => {
      beforeEach(async () => {
        stop = checkPage(true)
        main.textContent = kept(lines)
        await warned()
        // None of its lines passes any more.
        forget()
      })

      test('only that one is asked for', async () => {
        main.textContent = draw(kept('Done'))
        expect(await warned()).toEqual([])
      })

      test('that one is asked for', async () => {
        main.textContent = draw('Raw')
        expect(await warned()).toHaveLength(1)
      })
    })

    test.each<{ where: string; draw: (line: string) => string }>([
      {
        where: 'between two of them',
        draw: line => `${lines.slice(0, from(50))}${line}\n${lines.slice(from(50))}`
      },
      { where: 'in place of the first one', draw: line => `${line}\n${lines.slice(from(1))}` },
      { where: 'in front of the first one', draw: line => `${line} ${lines}` }
    ])('of lines that passed and one $where, each is asked for', async ({ draw }) => {
      stop = checkPage(true)
      main.textContent = kept(lines)
      expect(await warned()).toEqual([])
      forget()
      main.textContent = draw(kept('Done'))
      expect(await warned()).toHaveLength(1)
    })

    test.each([
      { which: 'the one before them', before: 'Raw', after: 'Done' },
      { which: 'the one after them', before: 'Done', after: 'Raw' }
    ])('of a line on each side of those that passed, $which is asked for', async texts => {
      stop = checkPage(true)
      main.textContent = kept(lines)
      await warned()
      forget()
      kept('Done')
      main.textContent = `${texts.before}\n${lines}${texts.after}`
      expect(await warned()).toHaveLength(1)
    })

    test('a last line that is cut is told from the one it starts', async () => {
      stop = checkPage(true)
      main.textContent = kept(lines)
      await warned()
      forget()
      main.textContent = `${kept('Done')}\n${lines.slice(0, lines.lastIndexOf(' added'))}`
      expect(await warned()).toHaveLength(1)
    })

    test('a short text in its place is asked for whole', async () => {
      stop = checkPage(true)
      main.textContent = kept(lines)
      await warned()
      forget()
      main.textContent = lines.slice(0, from(2))
      expect(await warned()).toHaveLength(1)
    })

    test('a line is told from one that only ends as it', async () => {
      stop = checkPage(true)
      main.textContent = kept(`First ${lines}${lines}`)
      await warned()
      forget()
      main.textContent = lines + kept('Done')
      expect(await warned()).toEqual([])
    })

    test('its last line, which may go on, is asked for whole', async () => {
      stop = checkPage(true)
      for (const end of ['', 'Wait', 'Waiting for more\n', 'Waiting for more\nDone']) {
        main.textContent = kept(lines + end)
        expect(await warned()).toEqual([])
      }
    })

    test('one that starts otherwise is asked for from its start', async () => {
      stop = checkPage(true)
      main.textContent = kept(lines)
      expect(await warned()).toEqual([])
      main.textContent = `Raw${lines.slice('Raw'.length)}`
      expect(await warned()).toHaveLength(1)
    })
  })

  test('two long texts that start the same are both reported, in two places', async () => {
    stop = checkPage(true)
    const start = 'The payment could not be processed, because '
    main.title = `${start}the card was declined`
    main.innerHTML = `<p>${start}the card has expired</p><p>${start}the card is unknown</p>`
    expect(await warned()).toEqual([
      about(
        { text: `${start}the card was declined`, element: 'body > main', attribute: 'title' },
        {
          text: `${start}the card has expired`,
          element: 'body > main > p:nth-of-type(1)',
          attribute: null
        },
        {
          text: `${start}the card is unknown`,
          element: 'body > main > p:nth-of-type(2)',
          attribute: null
        }
      )
    ])
    main.innerHTML = `<p>${start}the card has expired</p><p>${start}the card is unknown</p>`
    expect(await warned()).toEqual([])
  })

  test('two long texts that start the same are both reported, in two attributes of an element', async () => {
    stop = checkPage(true)
    const start = 'The payment could not be processed, because '
    main.title = `${start}the card was declined`
    main.ariaLabel = `${start}the card has expired`
    expect(await warned()).toEqual([
      about(
        { text: `${start}the card was declined`, element: 'body > main', attribute: 'title' },
        { text: `${start}the card has expired`, element: 'body > main', attribute: 'aria-label' }
      )
    ])
  })

  test('texts that take more than one message are each said, in messages a log holds whole', async () => {
    const texts = Array.from({ length: 300 }, (_, index) => ({
      text: `${'a'.repeat(index + 1)} ${wordOf(index)}`,
      element: `body > main > x-${'b'.repeat(index + 1)}`,
      attribute: null
    }))
    main.innerHTML = texts
      .map(({ text, element }) => {
        const name = element.slice('body > main > '.length)
        return `<${name}>${text}</${name}>`
      })
      .join('')
    stop = checkPage(true)
    const messages = (await warned()).flat() as string[]
    expect(messages.length).toBeGreaterThan(1)
    // Vite logs no more of a message than this.
    expect(messages.filter(message => message.length > 10_000)).toEqual([])
    expect(messages.flatMap(message => message.split('\n').slice(2))).toEqual(
      texts.flatMap(text => (about(text) as string[])[0].split('\n').slice(2))
    )
  })

  describe('texts in places that are alike', () => {
    /**
     * The rows of a table, each with a name of its own.
     *
     * @param count - How many.
     * @param start - What each name starts with.
     * @returns The HTML.
     */
    function rows(count: number, start: string): string {
      return Array.from(
        { length: count },
        (_, index) => `<li id="row-${index}">${start}${'a'.repeat(index)}</li>`
      ).join('')
    }

    /**
     * What is reported once the page held what a test put in it.
     *
     * @returns The lines, without the messages they are in.
     */
    async function lines(): Promise<string[]> {
      return (await warned()).flatMap(([message]) => String(message).split('\n').slice(2))
    }

    test('the first ones are reported, and the last of them says that no other is', async () => {
      stop = checkPage(true)
      main.innerHTML = `<ul>${rows(25, 'Ada')}</ul>`
      const said = await lines()
      expect(said).toHaveLength(20)
      expect(said.filter(line => line.includes('(others in places like this'))).toEqual([
        `    li#row-19  'Ada${'a'.repeat(19)}'  (others in places like this are not named)`
      ])
    })

    test('none is reported later, while those in other places are', async () => {
      stop = checkPage(true)
      main.innerHTML = `<ul>${rows(20, 'Ada')}</ul>`
      expect(await lines()).toHaveLength(20)
      main.innerHTML = `<ul>${rows(3, 'Bea')}</ul><p>Bea</p><ul title="Names"></ul>`
      expect(await lines()).toEqual([
        "    body > main > p  'Bea'",
        "    body > main > ul:nth-of-type(2)  (title)  'Names'"
      ])
    })

    test('those that come one by one are counted together', async () => {
      stop = checkPage(true)
      const said: string[] = []
      for (let index = 0; index < 25; index++) {
        main.textContent = `${'a'.repeat(index)} is the status`
        said.push(...(await lines()))
      }
      expect(said).toHaveLength(20)
      expect(said.at(-1)).toMatch(/ {2}\(others in places like this are not named\)$/u)
    })

    test('one that passed, or that was reported, is not counted', async () => {
      stop = checkPage(true)
      const shown = [
        ...Array.from({ length: 30 }, (_, index) => kept(`Ada ${index}`)),
        'Bea',
        'Bea'
      ]
      const texts = [...shown, 'Cleo'].map(text => `<li>${text}</li>`)
      main.innerHTML = `<ul>${texts.join('')}</ul>`
      expect(await lines()).toEqual([
        "    body > main > ul > li:nth-of-type(31)  'Bea'",
        "    body > main > ul > li:nth-of-type(33)  'Cleo'"
      ])
    })
  })

  describe('a node that changes many times at once', () => {
    test('a text is read once', async () => {
      const text = new Text('')
      main.append(text)
      stop = checkPage(true)
      for (let index = 0; index < 100; index++) {
        text.data += 'a'
      }
      // Its own change, and what it is in.
      main.append(text)
      const data = vi.spyOn(CharacterData.prototype, 'data', 'get')
      try {
        expect(await warned(0)).toEqual([])
        expect(data).toHaveBeenCalledOnce()
      } finally {
        data.mockRestore()
      }
      expect(await warned()).toEqual([
        about({ text: 'a'.repeat(100), element: 'body > main', attribute: null })
      ])
    })

    test('an attribute is read once', async () => {
      const element = document.createElement('p')
      main.append(element)
      stop = checkPage(true)
      for (let index = 0; index < 100; index++) {
        element.title += 'a'
      }
      getAttribute.mockClear()
      expect(await warned(0)).toEqual([])
      const titles = getAttribute.mock.calls.filter(([name]) => name === 'title')
      expect(titles).toHaveLength(1)
      expect(await warned()).toEqual([
        about({ text: 'a'.repeat(100), element: 'body > main > p', attribute: 'title' })
      ])
    })

    test('an attribute of an element that is added is read with it', async () => {
      stop = checkPage(true)
      const element = document.createElement('p')
      main.append(element)
      element.title = 'Hint'
      getAttribute.mockClear()
      expect(await warned(0)).toEqual([])
      const titles = getAttribute.mock.calls.filter(([name]) => name === 'title')
      expect(titles).toHaveLength(1)
      expect(await warned()).toEqual([
        about({ text: 'Hint', element: 'body > main > p', attribute: 'title' })
      ])
    })

    test('an element that is added, and holds one added before, is read once', async () => {
      stop = checkPage(true)
      const list = document.createElement('ul')
      main.append(list)
      for (let index = 0; index < 100; index++) {
        list.append(document.createElement('li'))
        list.lastElementChild!.textContent = kept('Ada')
      }
      previousSibling.mockClear()
      expect(await warned()).toEqual([])
      // Of each item, and of the text in it.
      expect(previousSibling).toHaveBeenCalledTimes(200)
      // Once it was read, it is not read again as something else changes.
      previousSibling.mockClear()
      main.append(document.createElement('hr'))
      expect(await warned()).toEqual([])
      expect(previousSibling).not.toHaveBeenCalled()
    })
  })

  describe('a page whose changes take it long to read', () => {
    /** How long the check rests after a report that took 100 ms. */
    const REST = 900

    beforeEach(async () => {
      warn.mockImplementation(() => {
        vi.advanceTimersByTime(100)
      })
      stop = checkPage(true)
      main.textContent = 'Inbox'
      await warned()
    })

    test('what comes while it rests is read once it has, as the page holds it then', async () => {
      main.textContent = 'Sending'
      expect(await warned(REST - 1)).toEqual([])
      main.innerHTML = '<p title="Hint">Sent</p>'
      expect(await warned(MOMENT)).toEqual([])
      expect(await warned(1)).toEqual([
        about(
          { text: 'Hint', element: 'body > main > p', attribute: 'title' },
          { text: 'Sent', element: 'body > main > p', attribute: null }
        )
      ])
    })

    test('each change that comes while it rests is read once it has', async () => {
      for (const text of ['Sending', 'Sent']) {
        main.append(Object.assign(document.createElement('p'), { textContent: text }))
        expect(await warned(REST / 2)).toEqual([])
      }
      expect(await warned()).toEqual([
        about(
          { text: 'Sending', element: 'body > main > p:nth-of-type(1)', attribute: null },
          { text: 'Sent', element: 'body > main > p:nth-of-type(2)', attribute: null }
        )
      ])
    })

    test('what comes while it rests is reported as the page is left', async () => {
      main.textContent = 'Sent'
      expect(await warned(0)).toEqual([])
      globalThis.dispatchEvent(new Event('pagehide'))
      expect(await warned(0)).toEqual([
        about({ text: 'Sent', element: 'body > main', attribute: null })
      ])
    })

    test('nothing is read once the check has ended', async () => {
      main.textContent = 'Sent'
      expect(await warned(0)).toEqual([])
      stop()
      globalThis.dispatchEvent(new Event('pagehide'))
      expect(await warned(REST + MOMENT)).toEqual([])
    })
  })

  test('a page that is checked is not checked again until that ends', async () => {
    stop = checkPage(true)
    // As the script of the next page does, which a library puts in this one.
    const second = checkPage(true)
    main.textContent = 'Inbox'
    expect(await warned()).toEqual([
      about({ text: 'Inbox', element: 'body > main', attribute: null })
    ])
    second()
    main.textContent = 'Sent'
    expect(await warned()).toEqual([
      about({ text: 'Sent', element: 'body > main', attribute: null })
    ])
    stop()
    main.textContent = ''
    stop = checkPage(true)
    main.textContent = 'Drafts'
    expect(await warned()).toEqual([
      about({ text: 'Drafts', element: 'body > main', attribute: null })
    ])
  })

  test('what is reported is sent to the dev server too, in as many parts', async () => {
    const send = vi.fn<(event: string, data: unknown) => void>()
    document.documentElement.lang = 'ja'
    stop = checkPage(true, [], { send })
    main.innerHTML = '<h1 title="Hint">Inbox</h1>'
    const page = { page: location.pathname, lang: 'ja' }
    expect(await warned()).toHaveLength(1)
    expect(send.mock.calls).toEqual([
      [
        'intlify:unlocalized',
        {
          ...page,
          texts: [
            { text: 'Hint', element: 'body > main > h1', attribute: 'title' },
            { text: 'Inbox', element: 'body > main > h1', attribute: null }
          ]
        }
      ]
    ])
    send.mockClear()
    main.append(
      ...Array.from({ length: 100 }, (_, index) => {
        const element = document.createElement(`x-${'b'.repeat(index + 1)}`)
        element.textContent = `${'a'.repeat(100)} ${wordOf(index)}`
        return element
      })
    )
    expect((await warned()).length).toBe(send.mock.calls.length)
    expect(send.mock.calls.length).toBeGreaterThan(1)
  })

  test('a page that shows its console is told of no message of the check', async () => {
    main.innerHTML = '<p></p><pre></pre>'
    const [status, log] = [main.querySelector('p')!, main.querySelector('pre')!]
    warn.mockImplementation((message: string) => {
      log.append(...message.split('\n').map(line => `${line}\n`))
    })
    stop = checkPage(true)
    status.textContent = 'Saved'
    const saved = about({ text: 'Saved', element: 'body > main > p', attribute: null })
    expect(await warned()).toEqual([saved])
    expect(log.textContent).toBe(`${saved[0] as string}\n`)
    // What the page itself puts there later is read again.
    log.append('Ready')
    expect(await warned()).toEqual([
      about({ text: 'Ready', element: 'body > main > pre', attribute: null })
    ])
  })

  test('a page that shows its console in words of its own is told of no message of the check', async () => {
    main.innerHTML = '<p></p><ul></ul>'
    const [status, log] = [main.querySelector('p')!, main.querySelector('ul')!]
    warn.mockImplementation((message: string) => {
      for (const line of message.split('\n')) {
        const item = document.createElement('li')
        item.textContent = `Warning: ${line}`
        log.append(item)
      }
    })
    stop = checkPage(true)
    status.textContent = 'Saved'
    expect(await warned()).toEqual([
      about({ text: 'Saved', element: 'body > main > p', attribute: null })
    ])
    expect(await warned()).toEqual([])
    expect(log.lastElementChild!.textContent).toBe("Warning:     body > main > p  'Saved'")
  })

  test('a message of the check that a page shows later, a line in each element, is not reported', async () => {
    main.innerHTML = '<p></p><pre></pre>'
    const [status, log] = [main.querySelector('p')!, main.querySelector('pre')!]
    warn.mockImplementation((message: string) => {
      setTimeout(() => {
        log.append(
          ...message.split('\n').map(line => {
            const shown = document.createElement('div')
            shown.textContent = line
            return shown
          })
        )
      })
    })
    stop = checkPage(true)
    status.textContent = 'Saved'
    expect(await warned()).toHaveLength(1)
    // It comes after the message, and would be reported a moment after that.
    expect(await warned(2 * MOMENT)).toEqual([])
    expect([...log.children].map(line => line.textContent)).toContain(
      "    body > main > p  'Saved'"
    )
  })

  test('a message of the check that a page shows later is not reported', async () => {
    main.innerHTML = '<p></p><pre></pre>'
    const [status, log] = [main.querySelector('p')!, main.querySelector('pre')!]
    warn.mockImplementation((message: string) => {
      setTimeout(() => {
        log.textContent += `${message}\n`
      })
    })
    stop = checkPage(true)
    status.textContent = 'Saved'
    expect(await warned()).toHaveLength(1)
    expect(await warned(2 * MOMENT)).toEqual([])
    expect(log.textContent).toContain("'Saved'")
  })

  test('an open shadow root is checked too, from its start and as it changes', async () => {
    const card = document.createElement('div')
    const root = card.attachShadow({ mode: 'open' })
    root.innerHTML = '<p>Plan</p>'
    main.append(card)
    stop = checkPage(true)
    expect(await warned()).toEqual([
      about({ text: 'Plan', element: 'body > main > div > #shadow-root > p', attribute: null })
    ])
    root.querySelector('p')!.textContent = 'Price'
    expect(await warned()).toEqual([
      about({ text: 'Price', element: 'body > main > div > #shadow-root > p', attribute: null })
    ])
    // One added while the page runs is, as well.
    const later = document.createElement('div')
    const added = later.attachShadow({ mode: 'open' })
    main.append(later)
    expect(await warned()).toEqual([])
    added.append('Total')
    expect(await warned()).toEqual([
      about({ text: 'Total', element: 'body > main > div:nth-of-type(2)', attribute: null })
    ])
  })

  test('an open shadow root of another page is checked as it changes, not from its start', async () => {
    const card = document.createElement('div')
    const root = card.attachShadow({ mode: 'open' })
    root.innerHTML = '<p>Plan</p>'
    main.append(card)
    stop = checkPage(false)
    expect(await warned()).toEqual([])
    root.querySelector('p')!.textContent = 'Price'
    expect(await warned()).toEqual([
      about({ text: 'Price', element: 'body > main > div > #shadow-root > p', attribute: null })
    ])
  })

  test('a shadow root attached before the check is checked once its element is in the page', async () => {
    const card = document.createElement('div')
    const root = card.attachShadow({ mode: 'open' })
    stop = checkPage(true)
    main.append(card)
    expect(await warned()).toEqual([])
    root.append('Plan')
    expect(await warned()).toEqual([
      about({ text: 'Plan', element: 'body > main > div', attribute: null })
    ])
  })

  test('the shadow root an element of the page gets later is checked', async () => {
    main.innerHTML = '<div id="card"></div><late-card></late-card>'
    const card = main.querySelector('#card')!
    stop = checkPage(true)
    card.attachShadow({ mode: 'open' }).innerHTML = '<p>Plan</p>'
    expect(await warned()).toEqual([
      about({ text: 'Plan', element: 'div#card > #shadow-root > p', attribute: null })
    ])
    // An element of the page the application defines once it runs, as it often is.
    customElements.define(
      'late-card',
      class extends HTMLElement {
        constructor() {
          super()
          this.attachShadow({ mode: 'open' }).innerHTML = '<p title="Hint">Price</p>'
        }
      }
    )
    const element = 'body > main > late-card > #shadow-root > p'
    expect(await warned()).toEqual([
      about(
        { text: 'Hint', element, attribute: 'title' },
        { text: 'Price', element, attribute: null }
      )
    ])
    main.querySelector('late-card')!.shadowRoot!.querySelector('p')!.textContent = 'Total'
    expect(await warned()).toEqual([about({ text: 'Total', element, attribute: null })])
  })

  test('the shadow root of an element of another document, which shows nothing, is not checked', async () => {
    stop = checkPage(true)
    const other = new DOMParser().parseFromString('<div></div><p></p>', 'text/html')
    const root = other.querySelector('div')!.attachShadow({ mode: 'open' })
    root.innerHTML = '<i>Raw</i>'
    expect(await warned()).toEqual([])
    // Once the page takes the element, it is.
    main.append(other.querySelector('div')!)
    expect(await warned()).toEqual([
      about({ text: 'Raw', element: 'body > main > div > #shadow-root > i', attribute: null })
    ])
  })

  test('a shadow root is not checked once the check has ended, whatever attaches it', async () => {
    const card = document.createElement('div')
    main.append(card)
    stop = checkPage(true)
    // As a library does that puts its own in place of what is there, and calls it.
    const before = attaching.now as Element['attachShadow']
    stop()
    const root: ShadowRoot = Reflect.apply(before, card, [{ mode: 'open' }])
    root.append('Price')
    expect(await warned()).toEqual([])
  })

  test('a shadow root is attached as before, and a closed one is left alone', async () => {
    const before = attaching.now
    const card = document.createElement('div')
    main.append(card)
    stop = checkPage(true)
    const root = card.attachShadow({ mode: 'closed' })
    root.append('Plan')
    expect(root).toBeInstanceOf(ShadowRoot)
    expect(root.host).toBe(card)
    expect(await warned()).toEqual([])
    expect(() => card.attachShadow({ mode: 'open' })).toThrow('Shadow root cannot be created')
    stop()
    expect(attaching.now).toBe(before)
  })

  test('what took the place of the check in attaching a shadow root stays', () => {
    const before = attaching.now
    const other = vi.fn<() => void>()
    const end = checkPage(true)
    attaching.now = other
    try {
      end()
      expect(attaching.now).toBe(other)
    } finally {
      attaching.now = before
    }
  })

  test.each([
    {
      change: 'an element is not marked as written any more',
      html: '<p translate="no" title="Hint">Card <b>declined</b></p>',
      act: (element: Element) => element.removeAttribute('translate'),
      texts: [
        { text: 'Hint', element: 'body > main > p', attribute: 'title' },
        { text: 'Card', element: 'body > main > p', attribute: null },
        { text: 'declined', element: 'body > main > p > b', attribute: null }
      ]
    },
    {
      change: 'the reader edits an element no more',
      html: '<p contenteditable>Draft</p>',
      act: (element: Element) => element.removeAttribute('contenteditable'),
      texts: [{ text: 'Draft', element: 'body > main > p', attribute: null }]
    },
    {
      change: 'a field becomes a button',
      html: '<input type="text" value="Send">',
      act: (element: Element) => element.setAttribute('type', 'submit'),
      texts: [{ text: 'Send', element: 'body > main > input', attribute: 'value' }]
    },
    {
      change: 'a meta is named after it has its content',
      html: '<meta content="Bills">',
      act: (element: Element) => element.setAttribute('name', 'description'),
      texts: [{ text: 'Bills', element: 'body > main > meta', attribute: 'content' }]
    },
    {
      change: 'a meta gets its property after its content',
      html: '<meta content="Bills">',
      act: (element: Element) => element.setAttribute('property', 'og:title'),
      texts: [{ text: 'Bills', element: 'body > main > meta', attribute: 'content' }]
    }
  ])('a text that is read once $change is reported', async ({ html, act, texts }) => {
    main.innerHTML = html
    stop = checkPage(true)
    expect(await warned()).toEqual([])
    act(main.firstElementChild!)
    expect(await warned()).toEqual([about(...texts)])
  })

  test('the text a message gives is not reported, where it is shown as given', async () => {
    const { messages, parts } = recorded({
      locale: 'en',
      parameters: [['count'], []],
      kinds: [['number'], []],
      messages: [slots => `${Number(slots[0])} new messages`, null],
      parts: [null, () => ['Read the ', [0, 'b'], 'guide', [1, 'b'], '.']]
    })
    const context = { fail: () => {}, timeZone: 'UTC' }
    stop = checkPage(true)
    const text = messages[0]!([3], context)
    main.append(text)
    for (const part of parts![1]!([], context)) {
      if (typeof part === 'string') {
        main.append(part)
      }
    }
    main.append(document.createElement('hr'), text.toUpperCase())
    expect(await warned()).toEqual([
      about({ text: '3 NEW MESSAGES', element: 'body > main', attribute: null })
    ])
  })

  test('nothing is reported once the check ends', async () => {
    checkPage(true)()
    main.append('Inbox')
    expect(await warned()).toEqual([])
  })
})
