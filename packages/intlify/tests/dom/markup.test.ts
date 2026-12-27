import { afterEach, beforeEach, describe, expect, test, vi } from 'vite-plus/test'

import { heldOf, mayHoldTag } from '../../src/markup.ts'
import { hasPassed, kept } from '../../src/passed.ts'
import { shownIn } from '../../src/shown.ts'

import type * as Markup from '../../src/markup.ts'

// What HTML is parted at is told by the tests in `../markup.test.ts`, which
// need no page.

/**
 * Another copy of the module, which has asked the page for nothing.
 *
 * @param name - What tells it from the others.
 * @returns What it exports.
 */
async function copyOf(name: string): Promise<typeof Markup> {
  const { href } = new URL('../../src/markup.ts', import.meta.url)
  return (await import(/* @vite-ignore */ `${href}?${name}`)) as typeof Markup
}

/**
 * HTML made of some of `of`, which looks random and is the same each time.
 *
 * @param of - The parts.
 * @param count - How many to make.
 * @returns What was made, each with a number less than its length.
 */
function made(of: readonly string[], count: number): { html: string; length: number }[] {
  let state = 1
  const next = (below: number): number => {
    state = (Math.imul(state ^ (state >>> 15), state | 1) + 0x6d2b79f5) | 0
    return ((state ^ (state >>> 14)) >>> 0) % below
  }
  return Array.from({ length: count }, () => {
    const html = Array.from({ length: 1 + next(9) }, () => of[next(of.length)])
      .join('')
      .replaceAll('#', () => `k${next(2 ** 30).toString(36)}q`)
    return { html, length: next(html.length) }
  })
}

/**
 * The texts a page holds of HTML.
 *
 * @param held - What it holds.
 * @returns The texts, as they are.
 */
function textsOf(held: ReturnType<typeof heldOf>): string[] {
  return held.texts.map(({ text }) => text)
}

describe('mayHoldTag', () => {
  test.each([
    { of: 'a value', html: '<p title="Open"></p>', may: true },
    { of: 'a title', html: '<title>Open</title>', may: true },
    { of: 'an example', html: '<xmp>Open</xmp>', may: true },
    { of: 'any other element', html: '<button>Open</button>', may: false },
    { of: 'one whose name starts so', html: '<title-bar>Open</title-bar>', may: false }
  ])('the text of $of: $may', ({ html, may }) => {
    const page = new DOMParser().parseFromString(html, 'text/html')
    expect(shownIn(page).map(mayHoldTag)).toEqual([may])
  })
})

describe('heldOf', () => {
  describe('a reference to a character', () => {
    test.each([
      { written: '&hellip;', text: '…', value: '…' },
      { written: '&AMP;', text: '&', value: '&' },
      { written: '&#8212;', text: '—', value: '—' },
      { written: '&#146;', text: '’', value: '’' },
      { written: '&#0;', text: '\uFFFD', value: '\uFFFD' },
      { written: '&#xD83D;', text: '\uFFFD', value: '\uFFFD' },
      { written: '&#X2014', text: '—', value: '—' },
      { written: '&#99hips', text: 'chips', value: 'chips' },
      { written: '&#99=3', text: 'c=3', value: 'c=3' },
      { written: '&#x;', text: '&#x;', value: '&#x;' },
      { written: '&copy', text: '©', value: '©' },
      { written: '&copy2', text: '©2', value: '&copy2' },
      { written: '&copy=2', text: '©=2', value: '&copy=2' },
      { written: '&unknown;', text: '&unknown;', value: '&unknown;' },
      { written: '&lt;b&gt;', text: '<b>', value: '<b>' }
    ])('$written is read as a page reads it, in a text and in a value', one => {
      expect(textsOf(heldOf(`a ${one.written}`))).toEqual([`a ${one.text}`])
      expect(textsOf(heldOf(`<b title="a ${one.written}">`))).toContain(`a ${one.value}`)
    })

    test('one in a value is read in both ways Chromium does', () => {
      const source = '<b title="&copyright; Ada">&copyright; Bea</b>'
      expect(textsOf(heldOf(source))).toEqual(['&copyright; Ada', '©right; Ada', '©right; Bea'])
    })

    test.each([
      { near: 'its own last sign', html: '<a title="&copyright; Ada">Bea</a>' },
      { near: 'that of another', html: '<a title="?page=1&section=2">Fish &amp; chips</a>' },
      { near: 'none', html: '<a title="?page=1&section=2">Fish and chips</a>' }
    ])('one in a value is given as the page holds it, near $near', ({ html }) => {
      const holder = document.createElement('div')
      holder.innerHTML = html
      const [{ text }] = shownIn(holder)
      expect(textsOf(heldOf(html))).toContain(text)
    })

    test('the page is not asked of a character by its number', async () => {
      const copy = await copyOf('numbers')
      const read = vi.spyOn(Element.prototype, 'innerHTML', 'set')
      try {
        expect(textsOf(copy.heldOf('&#20013;&#x6587;&#128512;'))).toEqual(['中文😀'])
        expect(read).not.toHaveBeenCalled()
      } finally {
        read.mockRestore()
      }
    })

    test('each is read once, and again once a thousand others were', async () => {
      const copy = await copyOf('references')
      const read = vi.spyOn(Element.prototype, 'innerHTML', 'set')
      try {
        expect(textsOf(copy.heldOf('a &amp; b<b title="c &amp; d">e &lt; f</b>'))).toEqual([
          'a & b',
          'c & d',
          'e < f'
        ])
        expect(read).toHaveBeenCalledTimes(2)
        for (let index = 2; index < 1000; index++) {
          copy.heldOf(`a &n${index};`)
        }
        expect(textsOf(copy.heldOf('a &amp; b'))).toEqual(['a & b'])
        expect(read).toHaveBeenCalledTimes(1000)
        copy.heldOf('a &more;')
        expect(textsOf(copy.heldOf('a &amp; b'))).toEqual(['a & b'])
        expect(read).toHaveBeenCalledTimes(1002)
      } finally {
        read.mockRestore()
      }
    })
  })

  test('of a tag, each value a page tells a reader is given, and no other', () => {
    const names = ['title', 'TITLE', 'alt', 'value', 'label', 'content', 'aria-label', 'class']
    const values = ['=#', '="#"', "='#'", ' =\n"# < #"', `='#"#'`, '="', '= ', '']
    const parts = [
      ...names.flatMap(name => values.map(value => ` ${name}${value}`)),
      ...['button', 'Submit', '"text"', ' = image '].map(type => ` type=${type}`),
      ...['description', "'a'"].map(name => ` name=${name}`),
      ...Array.from(` \n\t/="'<`)
    ]
    const elements = ['b', 'IMG', 'image', 'input', 'meta', 'option', 'button', 'th', 'track']
    const holder = document.createElement('template')
    const wrong = made(parts, 5000).flatMap(({ html }, index) => {
      const tag = `<${elements[index % elements.length]} ${html}>`
      holder.innerHTML = tag
      const [element] = holder.content.children
      // A page drops one whose last value has no end.
      if (element === undefined) {
        return []
      }
      const told = shownIn(holder.content).flatMap(({ attribute, text }) => (attribute ? text : []))
      const given = textsOf(heldOf(tag))
      return String(told.toSorted()) === String(given.toSorted()) ? [] : [{ tag, told, given }]
    })
    expect(wrong).toEqual([])
  })

  describe('a page that takes only trusted HTML', () => {
    afterEach(() => {
      vi.unstubAllGlobals()
      vi.restoreAllMocks()
    })

    test('it is given it, by one policy', async () => {
      const copy = await copyOf('trusted')
      const createHTML = vi.fn<(source: string) => string>(source => source)
      const createPolicy = vi.fn<
        (name: string, rules: object) => { createHTML: typeof createHTML }
      >(() => ({ createHTML }))
      vi.stubGlobal('trustedTypes', { createPolicy })
      expect(textsOf(copy.heldOf('<b>Fish</b>'))).toEqual(['Fish'])
      expect(createPolicy).not.toHaveBeenCalled()
      expect(textsOf(copy.heldOf('<b>Salt &amp; vinegar&hellip;</b>'))).toEqual(['Salt & vinegar…'])
      expect(createPolicy.mock.calls.map(([name]) => name)).toEqual(['intlify'])
      expect(createHTML.mock.calls).toEqual([
        ['<i title="&amp;">&amp;</i><!---->'],
        ['<i title="&hellip;">&hellip;</i><!---->']
      ])
    })

    test('one that lets no policy be made is asked once, and what HTML itself needs is read', async () => {
      const copy = await copyOf('refused')
      const createPolicy = vi.fn<() => never>(() => {
        throw new TypeError('Policy "intlify" disallowed')
      })
      vi.stubGlobal('trustedTypes', { createPolicy })
      expect(
        textsOf(copy.heldOf('<b title="&LT;now&gt;">Fish</b> &amp; &#99;hips&hellip;'))
      ).toEqual(['<now>', 'Fish', ' & chips&hellip;'])
      expect(createPolicy).toHaveBeenCalledOnce()
    })
  })

  describe('a page holds no text of HTML but what is given, whatever element that is set in', () => {
    // Each `#` stands for a word of its own.
    const parts = [
      '#',
      '# &amp; #',
      '&lt;b&gt;&hellip;#',
      '# < # <3 # > #',
      '\n#\f#\n',
      '#<Style<#>>#',
      '<b>',
      '</b>',
      '<p title="#">',
      '</p>',
      '<br>',
      '</br>',
      '<form>',
      '</form>',
      '</>',
      '<a title=# href=/a/>',
      `<b title='# > #'class="#">`,
      '<i title="# <b> #"/>',
      '<#>',
      '<table title="#">',
      '</table>',
      '<caption>#',
      '<col title="#">',
      '<tbody>',
      '<tr title="#">',
      '</tr>',
      '<td>#</td>',
      '<th abbr="#">#',
      '<select>',
      '</select>',
      '<option label="#">#',
      '<input type="button" value="#">',
      '<input value="#" type=submit>',
      '<i title="&copyright; #">&degC; #</i>',
      '<image alt="#">',
      '<svg>',
      '</svg>',
      '<foreignObject>',
      '<math><mi>#</mi>',
      '<title># <b> #</title>',
      '<title/>',
      '<xmp># <b> #</xmp>',
      '<![CDATA[# <b> #]]>',
      '<style/>',
      '<textarea placeholder="#">#</textarea>',
      '<iframe>#</iframe>',
      '<noscript><p>#</noscript>',
      '<noscript><img alt="#">',
      '<template>',
      '</template>',
      '<template><td title="#">#</template>',
      '<!-- # > # -->',
      '<!-->',
      '<!-- # --!>',
      '<?#?>',
      '<!DOCTYPE html>'
    ]
    // Where these are in a part of a drawing, only the page knows that they hold elements.
    const more = ['<style>p > b { content: "#" }</style>', `<script>"<tr><b title='#'>"</script>`]

    /** A place HTML is set in. */
    type Place = {
      /** What it is. */
      readonly name: string
      /** What HTML in it is made of. */
      readonly parts: readonly string[]
      /** Sets HTML in it, and gives what holds it. */
      readonly set: (html: string) => Node
    }

    /**
     * What sets HTML in an element.
     *
     * @param make - Makes the element.
     * @returns A function that sets it in one, and gives that.
     */
    function setIn(make: () => Element | ShadowRoot): (html: string) => Node {
      return html => {
        const holder = make()
        holder.innerHTML = html
        return holder instanceof HTMLTemplateElement ? holder.content : holder
      }
    }

    const places: readonly Place[] = [
      ...['div', 'p', 'button', 'select', 'table', 'tbody', 'tr', 'td', 'template'].map(name => ({
        name: `a <${name}>`,
        parts: [...parts, ...more],
        set: setIn(() => document.createElement(name))
      })),
      {
        name: 'a drawing',
        parts,
        set: setIn(() => document.createElementNS('http://www.w3.org/2000/svg', 'g'))
      },
      {
        name: 'a shadow root',
        parts: [...parts, ...more],
        set: setIn(() => document.createElement('div').attachShadow({ mode: 'open' }))
      },
      {
        name: 'a page of its own',
        parts: [...parts, ...more],
        set: html => new DOMParser().parseFromString(html, 'text/html')
      }
    ]

    /**
     * The texts in a node that did not pass, which a test expects to be none.
     *
     * @param node - The node.
     * @returns The texts.
     */
    function missedIn(node: Node): string[] {
      return shownIn(node)
        .filter(shown => !hasPassed(shown.text, undefined, mayHoldTag(shown)))
        .map(({ text }) => text)
    }

    beforeEach(() => {
      Reflect.deleteProperty(globalThis, Symbol.for('intlify.passed'))
    })

    test.each(places)('$name', place => {
      const missed = made(place.parts, 400).flatMap(({ html }) => {
        const page = place.set(html)
        kept(html)
        return missedIn(page).map(text => ({ html, text }))
      })
      expect(missed).toEqual([])
    })

    test.each(places)('$name, before the rest of it comes', place => {
      // One that is long is known by what it grew from.
      const start = '<p>Ada</p>'.repeat(100)
      const missed = made(place.parts, 400).flatMap(({ html, length }) => {
        const page = place.set(html.slice(0, length))
        kept(start + html.slice(0, length))
        kept(start + html)
        return missedIn(page).map(text => ({ html, length, text }))
      })
      expect(missed).toEqual([])
    })
  })
})
