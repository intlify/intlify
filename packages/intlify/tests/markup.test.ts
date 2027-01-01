import { afterEach, describe, expect, test, vi } from 'vite-plus/test'

import { heldOf, holdsTag, mayBeMarkup, withTag } from '../src/markup.ts'

/**
 * The texts a page holds of HTML that is whole.
 *
 * @param source - The HTML.
 * @returns The texts.
 */
function textsOf(source: string): readonly string[] {
  return held(source).texts
}

/**
 * What a page holds of HTML that is made with no value.
 *
 * @param source - The HTML.
 * @param lengths - How long the starts of it are that a page held before.
 * @returns What it holds, the texts as they are.
 */
function held(
  source: string,
  lengths?: readonly number[]
): { texts: string[]; ends: string[]; takesTags: boolean } {
  const { texts, ends, takesTags } = heldOf(source, lengths)
  return { texts: texts.map(({ text }) => text), ends: ends.map(({ text }) => text), takesTags }
}

describe('mayBeMarkup', () => {
  afterEach(() => {
    vi.unstubAllGlobals()
  })

  test.each(['a<br>b', 'a</p>', 'a<!-- b -->', '5 < 6', 'a &lt; b', 'a &#38; b', 'a &AMP b'])(
    '%s may be',
    text => {
      expect(mayBeMarkup(text)).toBe(true)
    }
  )

  test.each(['Terms & conditions', 'R & D: 3 &4', 'a > b', ''])('%j may not', text => {
    expect(mayBeMarkup(text)).toBe(false)
  })

  test.each([
    { text: 'a > b', may: true },
    { text: 'a & b', may: false }
  ])('in happy-dom, $text: $may', ({ text, may }) => {
    vi.stubGlobal('happyDOM', {})
    expect(mayBeMarkup(text)).toBe(may)
  })
})

describe('holdsTag', () => {
  test.each(['Read <b', '<Previous', 'Ada</p>', '<!-- note', '<?xml'])('%s holds one', text => {
    expect(holdsTag(text)).toBe(true)
  })

  test.each(['5 < 6', 'I <3 it', 'Ada <', 'Q&A', ''])('%j holds none', text => {
    expect(holdsTag(text)).toBe(false)
  })
})

/** A value longer than Chromium matches with a pattern, with a letter that takes two bytes, as a photo in a page has. */
const long = `’${'A'.repeat(9_000_000)}`

describe('withTag', () => {
  test.each([
    { from: 'after a value that is one of an attribute', text: '">Open</b>', texts: ['Open'] },
    { from: 'between two attributes', text: ' title="Later">Open', texts: ['Later', 'Open'] },
    { from: 'in a value', text: ' items" alt="Later">Open', texts: [' items', 'Later', 'Open'] },
    { from: 'in one between other quotes', text: " items'>Open", texts: [' items', 'Open'] },
    { from: 'before another value', text: '" title="Later" class="', texts: ['Later'] },
    { from: 'before one between other quotes', text: "' title='Later' id='", texts: ['Later'] },
    { from: 'that a slash ends', text: '/>Open', texts: ['Open'] },
    { from: 'that a slash ends after a value without quotes', text: '\0 />Open', texts: ['Open'] },
    { from: 'that a slash ends after a space', text: '" />Open', texts: ['Open'] },
    { from: 'that a slash ends after another value', text: 'a" />Open', texts: ['Open'] },
    { from: 'that a name ends', text: '" checked>Open', texts: ['Open'] },
    { from: 'that a value without quotes ends', text: "' value=\0>Open", texts: ['Open'] }
  ])('a text from a tag $from is given with its start', ({ text, texts }) => {
    expect(withTag(text).flatMap(textsOf)).toEqual(expect.arrayContaining(texts))
  })

  test.each([
    'Save all',
    'R & D = 3',
    'Settings > Privacy',
    'Settings /> Privacy',
    '> Privacy',
    '\0 > Privacy',
    'a "b" > c',
    '"Inbox" > Sent',
    "'Tis late > wait",
    '" or "stop" > wait',
    'all</b> of "it"',
    '</li><li title="Open">',
    ''
  ])('%j is from none', text => {
    expect(withTag(text)).toEqual([])
  })
})

describe('heldOf', () => {
  test('each text is given as it is written between two tags, and each value a reader is told', () => {
    const source = '<b title="Open now">Fish</b> and chips<br>\n<img alt="Salt">Pepper'
    expect(textsOf(source)).toEqual(['Open now', 'Fish', ' and chips', 'Salt', 'Pepper'])
  })

  test('HTML with no letter in it has none', () => {
    expect(held('<i class="a">5</i> · <b>6</b>')).toEqual({
      texts: [],
      ends: [],
      takesTags: false
    })
  })

  describe('what parts two texts', () => {
    test.each([
      { is: 'a tag', part: '<b>' },
      { is: 'a tag in capitals', part: '<BR>' },
      { is: 'a tag that a slash closes', part: '<br/>' },
      { is: 'a tag of an element of the page', part: '<my-tag.a>' },
      { is: 'a tag over two lines', part: '<a\n  href="/open"\n>' },
      { is: 'a tag that ends after the name of an attribute', part: '<b hidden>' },
      { is: 'an end tag', part: '</b>' },
      { is: 'an end tag in capitals', part: '</B >' },
      { is: 'an end tag without a name', part: '</>' },
      { is: 'an end tag with a space before its name', part: '</ b>' },
      { is: 'an end tag with a value', part: '</b class="2 > 1">' },
      { is: 'a comment', part: '<!-- a > b -->' },
      { is: 'a comment that has a tag', part: '<!-- <b title="a -->' },
      { is: 'a comment over two lines', part: '<!-- a > b\n-->' },
      { is: 'a comment that ends as few do', part: '<!-- a > b --!>' },
      { is: 'a comment that has signs like its end', part: '<!-- a -> b -- > c -->' },
      { is: 'an empty comment', part: '<!---->' },
      { is: 'an empty comment, a hyphen shorter', part: '<!--->' },
      { is: 'an empty comment, two shorter', part: '<!-->' },
      { is: 'a type of document', part: '<!DOCTYPE html>' },
      { is: 'an instruction', part: '<?a "b?>' },
      { is: 'a sign that starts no tag', part: ' < ' },
      { is: 'what ends a text of a drawing', part: ']]>' }
    ])('$is', ({ part }) => {
      expect(textsOf(`Ada${part}Bea`).map(text => text.trim())).toEqual(['Ada', 'Bea'])
    })

    test.each([
      { is: 'a comment', part: `<!--${long}-->` },
      { is: 'an instruction', part: `<?${long}>` }
    ])('$is that is longer than a pattern may match', ({ part }) => {
      expect(textsOf(`Ada${part}Bea`)).toEqual(['Ada', 'Bea'])
    })

    test.each([' > ', ' -> ', ' --> ', '>', ' & '])('%j parts none', sign => {
      expect(textsOf(`Ada${sign}Bea`)).toEqual([`Ada${sign}Bea`])
    })

    test.each(['1', '-', '"', '=', ''])('no element is one of the name %j', name => {
      expect(textsOf(`Ada<${name} title="Bea">`)).toEqual(['Ada', `${name} title="Bea">`])
    })
  })

  describe('the value of an attribute', () => {
    test.each([
      { how: 'in quotes', source: '<b title="Open now">' },
      { how: 'in single quotes', source: "<b title='Open now'>" },
      { how: 'with spaces around the sign', source: '<b title = "Open now">' },
      { how: 'with line breaks around it', source: '<b title\n=\r\n"Open now">' },
      { how: 'with a name in capitals', source: '<b TITLE="Open now">' },
      { how: 'after another', source: '<b class="a > b" title="Open now">' },
      { how: 'after another in single quotes', source: `<b class='"' title="Open now">` },
      { how: 'after one without quotes', source: `<b class=it's title="Open now">` },
      { how: 'after one without a value', source: '<b hidden title="Open now">' },
      { how: 'after one with a sign and no value', source: '<b class="" title="Open now">' },
      { how: 'right after the quote of another', source: '<b class="a"title="Open now">' },
      { how: 'right after a slash', source: '<b/title="Open now"/>' },
      { how: 'after a name and a slash', source: '<b hidden/title="Open now">' },
      { how: 'after a sign without a name', source: '<b ="a" title="Open now">' },
      { how: 'on the next line', source: '<b\n\ttitle="Open now"\n>' },
      {
        how: 'after a longer one than a pattern may match',
        source: `<b id="${long}" title="Open now">`
      },
      { how: 'after a long one in single quotes', source: `<b id='${long}' title="Open now">` },
      { how: 'after a long one without quotes', source: `<b id=${long} title="Open now">` },
      { how: 'after a name as long', source: `<b ${long} title="Open now">` },
      { how: 'on an element with a name as long', source: `<b${long} title="Open now">` }
    ])('is given $how', ({ source }) => {
      expect(textsOf(source)).toEqual(['Open now'])
    })

    test.each(['\t', '\n', '\f', '\r', ' '])('is given with a %j between its signs', space => {
      const tag = ['<b', 'class', '=', 'c', 'title', '=', '"Open now"', 'lang', '=', 'en', '>']
      expect(textsOf(`${tag.join(space)}Ada`)).toEqual(['Open now', 'Ada'])
    })

    test.each([
      '<b aria-label="Open now">',
      '<a download="Open now">',
      '<img alt="Open now">',
      '<IMG ALT="Open now">',
      '<image alt="Open now">',
      '<input alt="Open now">',
      '<input placeholder="Open now">',
      '<input type="submit" value="Open now">',
      '<input value="Open now" type=BUTTON>',
      '<input value="Open now" type="&#98;utton">',
      '<meta name="description" content="Open now">',
      '<meta content="Open now" property="og:title">',
      '<meta content="Open now" property="og&#x3A;title">',
      '<option label="Open now">',
      '<th abbr="Open now">',
      '<my-button label="Open now">',
      '<my-field value="Open now">'
    ])('is given where a reader may be told it: %s', source => {
      expect(textsOf(source)).toEqual(['Open now'])
    })

    test.each([
      '<b alt="Open now">',
      '<button value="Open now">',
      '<img label="Open now">',
      '<input type="radio" value="Open now">',
      '<input value="Open now">',
      '<input value="Open now" type="hidden">',
      '<meta name="robots" content="Open now">',
      '<meta content="Open now">',
      '<option value="Open now">'
    ])('is not given where no reader is: %s', source => {
      expect(textsOf(source)).toEqual([])
    })

    test.each([
      { first: 'with a value', source: '<b title="Open now" TITLE="Closed">', texts: ['Open now'] },
      { first: 'without one', source: '<b title TITLE="Closed">', texts: [] }
    ])('the first of two that have one name is the one, $first', ({ source, texts }) => {
      expect(textsOf(source)).toEqual(texts)
    })

    test.each(['<b title=>', '<b title= >', '<b title="">', '<b title>', '<b title =\n>', '<b =>'])(
      'what follows a tag that ends so is read: %j',
      tag => {
        expect(textsOf(`${tag}Ada`)).toEqual(['Ada'])
      }
    )

    test.each([
      {
        of: 'one that holds a tag',
        source: '<b title="Use <b> or </b>">',
        text: 'Use <b> or </b>'
      },
      { of: 'one that holds a quote', source: `<b title="it's">`, text: "it's" },
      { of: 'one that holds two', source: `<b title='a "b"'>`, text: 'a "b"' },
      { of: 'one without quotes', source: '<b title=Open>', text: 'Open' },
      { of: 'one without quotes on a line', source: '<b title=Open\nclass=c>', text: 'Open' },
      { of: 'one with a slash', source: '<b title=/a/b/ class=c>', text: '/a/b/' },
      { of: 'one with a sign', source: '<b title==a>', text: '=a' },
      { of: 'one with a quote in it', source: '<b title=a"b>', text: 'a"b' }
    ])('is given whole: $of', ({ source, text }) => {
      expect(textsOf(source)).toEqual([text])
    })

    test.each([
      { of: 'one no reader is told', source: '<b class="Open">' },
      { of: 'one whose name only ends so', source: '<b data-title="Open">' },
      { of: 'one whose name only starts so', source: '<b titles="Open">' },
      { of: 'one that is empty', source: '<b title="">' },
      { of: 'one without a value', source: '<b title class="Open">' },
      { of: 'one with a sign and no more', source: '<b title= >' }
    ])('is not given: $of', ({ source }) => {
      expect(textsOf(source)).toEqual([])
    })

    test('a sign that ends a tag ends it in a name too', () => {
      expect(textsOf('Ada<b ="a > Bea">Cid')).toEqual(['Ada', ' Bea">Cid'])
    })
  })

  describe('an element in which a tag is text', () => {
    test.each([
      {
        of: 'a title',
        source: '<title>Use <B> or <!-- c --></title>',
        text: 'Use <B> or <!-- c -->'
      },
      { of: 'a title in capitals', source: '<TITLE lang="en">Use <b></Title >', text: 'Use <b>' },
      { of: 'one with a reference', source: '<title>a<b> &amp; c</title>', text: 'a<b> & c' },
      { of: 'one whose end tag has a slash', source: '<title>a<b></title/>c', text: 'a<b>' },
      { of: 'the second', source: '<title>a</title><title>c<b></title>', text: 'c<b>' },
      { of: 'one after an end tag', source: '</title><title>a<b></title>', text: 'a<b>' },
      { of: 'an example', source: '<xmp>Use <?a?> &amp; b</xmp>', text: 'Use <?a?> &amp; b' },
      { of: 'one no tag ends', source: '<plaintext>Use </plaintext>', text: 'Use </plaintext>' },
      { of: 'one that ends with the HTML', source: '<title>Use </titles>', text: 'Use </titles>' },
      {
        of: 'what a drawing marks',
        source: '<svg><![CDATA[Use <b> &amp; c]]></svg>',
        text: 'Use <b> &amp; c'
      }
    ])('its text is given whole: $of', ({ source, text }) => {
      expect(textsOf(source)).toContain(text)
    })

    test.each([
      { of: 'a title', source: '<svg><title>Fish <b>and chips</b></title></svg>' },
      { of: 'an example', source: '<svg><xmp>Fish <b>and chips</b></xmp></svg>' },
      { of: 'one no tag ends', source: '<svg><plaintext>Fish <b>and chips' }
    ])('its texts are given too, as a drawing holds them: $of', ({ source }) => {
      expect(textsOf(source)).toEqual(expect.arrayContaining(['Fish ', 'and chips']))
    })

    test('what is marked in a drawing is a comment in no drawing, which the next sign ends', () => {
      expect(textsOf('Ada<![CDATA[a > Bea]]>Cid')).toEqual(['Ada', 'a > Bea', ' Bea', 'Cid'])
    })

    test.each(['title', 'xmp', 'noscript', 'script', 'style', 'textarea', 'iframe'])(
      'what follows a <%s> is read as it is, whatever that holds',
      name => {
        const source = `<${name}><b class="</${name}><i title="Open now">Ada</i>`
        expect(textsOf(source)).toEqual(expect.arrayContaining(['Open now', 'Ada']))
      }
    )

    test('a text is given from where the page may start it, whichever of the two that is', () => {
      // The comment is text in a title of a page, and holds the end tag in that of a drawing.
      expect(textsOf('<title><!-- </title><b title="Ada --> Bea">Cid')).toEqual(
        expect.arrayContaining(['Ada --> Bea', ' Bea">Cid'])
      )
    })

    test('a text after each of several comments is given', () => {
      expect(textsOf('<!-- a -->Ada<!-- b -->Bea<!-- c -->Cid')).toEqual(['Ada', 'Bea', 'Cid'])
    })

    test('comments nothing ends in many are read once', () => {
      expect(textsOf('<title>Ada<!--</title>'.repeat(60_000))).toHaveLength(60_000 * 2)
    })

    test('one that holds many of its name is read once', () => {
      expect(textsOf('<title>Ada\n'.repeat(1000))).toHaveLength(1001)
    })
  })

  describe('an element that holds no text of the page', () => {
    test.each(['iframe', 'noembed', 'noframes', 'script', 'style', 'textarea', 'SCRIPT'])(
      'nothing in a <%s> is given, and what follows it is',
      name => {
        const source = `<${name}>Ada <b title="Open now">Bea</b></${name}\n>Cid`
        expect(textsOf(source)).toEqual(['Cid'])
      }
    )

    test('one that is not closed ends with the HTML', () => {
      expect(textsOf('Ada<style>p > b { content: "</styles>" }')).toEqual(['Ada'])
    })

    test('what it says of itself is given', () => {
      expect(textsOf('<textarea placeholder="Write here">Ada</textarea>')).toEqual(['Write here'])
    })

    test.each([
      { place: 'a drawing', before: '<svg>' },
      { place: 'one with an attribute', before: '<svg viewBox="0 0 8 8">' },
      { place: 'one in capitals', before: '<SVG>' },
      { place: 'a formula', before: '<math>' },
      { place: 'a drawing after one in it', before: '<svg><svg></svg>' },
      { place: 'a drawing after one that is closed twice', before: '<svg></svg></svg><svg>' }
    ])('in $place, it may hold elements, which its end tag ends', ({ before }) => {
      const source = `${before}<style>/* <b title="Open now"> */</style>Ada`
      expect(textsOf(source)).toEqual(['Open now', 'Ada'])
    })

    test.each(['<svg></svg>', '<svg/>', '<svgs>', '<svg><math></math></svg>'])(
      'after %s, it holds none',
      before => {
        expect(textsOf(`${before}<style>/* <b title="Open now"> */</style>Ada`)).toEqual(['Ada'])
      }
    )

    test('one that a slash closes in a part of a drawing holds nothing', () => {
      expect(textsOf('<g><style/><text>Ada</text></g>')).toEqual(['Ada'])
    })

    test('one that a slash closes in a drawing is not what a later end tag ends', () => {
      const source = '<svg><title/><text>Ada</text></svg><title>Use <b</title>'
      expect(textsOf(source)).toEqual(expect.arrayContaining(['Ada', 'Use <b']))
    })

    test('many that a slash closes are read once', () => {
      expect(textsOf('<title/>Ada\n'.repeat(1000))).toHaveLength(1001)
    })
  })

  describe('a <noscript>', () => {
    test('its texts are given, as a template holds them', () => {
      expect(textsOf('<noscript><p title="Open now">Ada</p></noscript>Bea')).toEqual([
        'Open now',
        'Ada',
        'Bea'
      ])
    })
  })

  describe('a reference to a character, where there is no page', () => {
    test.each([
      { written: '&amp;', text: '&' },
      { written: '&LT;', text: '<' },
      { written: '&gt;', text: '>' },
      { written: '&quot;', text: '"' },
      { written: '&apos;', text: "'" },
      { written: '&nbsp;', text: '\u00A0' },
      { written: '&#99;', text: 'c' },
      { written: '&#x43;', text: 'C' },
      { written: '&#99', text: 'c' },
      { written: '&#x43', text: 'C' },
      { written: '&#0127;', text: String.fromCodePoint(127) },
      { written: '&#160;', text: '\u00A0' },
      { written: '&#xd7ff;', text: '\uD7FF' },
      { written: '&#xE000;', text: '\uE000' },
      { written: '&#1114111;', text: String.fromCodePoint(0x10ffff) }
    ])('$written is read', ({ written, text }) => {
      expect(textsOf(`Ada ${written} Bea`)).toEqual([`Ada ${text} Bea`])
    })

    test.each([
      '&hellip;',
      '&#0;',
      '&#128;',
      '&#159;',
      '&#xd800;',
      '&#xdfff;',
      '&#1114112;',
      '&#x110000;',
      '&#x;',
      '&#c;',
      '& ',
      '&;'
    ])('%s is left', written => {
      expect(textsOf(`Ada ${written} Bea`)).toEqual([`Ada ${written} Bea`])
    })
  })

  describe('HTML that is not whole yet', () => {
    test.each([
      { in: 'an attribute after it', source: 'Ada <a title="Open it" href="/op' },
      { in: 'one in single quotes', source: `Ada <a title='Open it' href='/op` },
      { in: 'one without quotes', source: 'Ada <a title="Open it" href=/op' },
      { in: 'the name of one', source: 'Ada <a title="Open it" hr' },
      { in: 'the space after it', source: 'Ada <a title="Open it" ' },
      { in: 'the sign before the value of one', source: 'Ada <a title="Open it" href=' },
      { in: 'one after the sign that ends a tag', source: 'Ada <a title="Open it" class="b [&>' },
      { in: 'one after a tag it holds', source: 'Ada <a title="Open it" data-b="<b>' }
    ])('a value of a tag that stops in $in is given', ({ source }) => {
      expect(held(source)).toMatchObject({ texts: ['Ada ', 'Open it'], takesTags: true })
    })

    test.each([
      { of: 'one in quotes', source: '<a title="Open the > re', text: 'Open the > re' },
      { of: 'one in single quotes', source: `<a title='Open "re`, text: 'Open "re' },
      { of: 'one without quotes', source: '<a title=Open', text: 'Open' }
    ])('a value that is not whole is given as far as it is there: $of', ({ source, text }) => {
      expect(held(source)).toMatchObject({ texts: [text], takesTags: true })
    })

    test.each([
      { in: 'a value before its first letter', source: 'Ada<a title="' },
      { in: 'the name of a tag', source: 'Ada<a' },
      { in: 'a tag before the sign that ends it', source: 'Ada<a title=""' },
      { in: 'the start of a title', source: 'Ada<title>' },
      { in: 'what a title holds', source: '<head><title>Ada' },
      { in: 'what a title with an attribute holds', source: '<title lang="en">Ada' },
      { in: 'what an element in capitals holds', source: '<XMP>Ada' }
    ])('a tag the page writes after what stops in $in may be text', ({ source }) => {
      expect(held(source).takesTags).toBe(true)
    })

    test('it may be before the end tag of a title is whole', () => {
      const stops = ['<title>Ada', '</', 'title', '>Bea']
      const takes = stops.map((_, index) => held(stops.slice(0, index + 1).join('')).takesTags)
      expect(takes).toEqual([true, true, true, false])
    })

    test.each([
      { in: 'a text', source: '<b class="<title>">Ada' },
      { in: 'the start of a tag', source: 'Ada<' },
      { in: 'the start of an end tag', source: '<i>Ada</' },
      { in: 'the name of an end tag', source: '<i>Ada</i' },
      { in: 'a comment', source: 'Ada<!-- a > b <b title="Save">' },
      { in: 'an instruction', source: 'Ada<?a' },
      { in: 'what is no element', source: 'Ada<!DOCTYPE' },
      { in: 'an element whose name only starts so', source: '<titles>Ada' }
    ])('one it writes after what stops in $in is none', ({ source }) => {
      expect(held(source)).toMatchObject({ texts: ['Ada'], takesTags: false })
    })
  })

  describe('HTML the source spells a part of, with a U+0000 for each other', () => {
    test.each([
      { part: 'a value in quotes', source: '<b title="\0" lang="\0">Open</b>', texts: ['Open'] },
      { part: 'one without quotes', source: '<img src=\0 alt="A cat">', texts: ['A cat'] },
      {
        part: 'what comes between two',
        source: '<b \0 title="Later">Open</b>',
        texts: ['Later', 'Open']
      },
      {
        part: 'an attribute right before another',
        source: '<b \0title="Later">Open</b>',
        texts: ['Later', 'Open']
      },
      { part: 'the name of one', source: '<b \0="Later" a\0title="Sooner">', texts: [] },
      { part: 'the name of a tag', source: '<\0 alt="Later">Open</\0>', texts: ['Later', 'Open'] },
      { part: 'the end of one', source: '<h\0 alt="Later">Open</h\0>', texts: ['Later', 'Open'] },
      { part: 'a text', source: '<b>Open \0</b>', texts: ['Open \0'] }
    ])('it may be $part', ({ source, texts }) => {
      expect(held(source)).toEqual({ texts, ends: [], takesTags: false })
    })
  })

  describe('what of each text is its own', () => {
    afterEach(() => {
      vi.unstubAllGlobals()
    })

    test('it is all of it, where the HTML is made with no value', () => {
      expect(heldOf('<b title="Open">Ada</b>').texts).toEqual([
        { text: 'Open', own: 'Open' },
        { text: 'Ada', own: 'Ada' }
      ])
    })

    test('it is what the HTML has of its own there, read as the text is', () => {
      const source = '<b title="Hi Ada">Ada &amp; Bea</b>Bye'
      const own = '<b title="Hi    ">    &amp;    </b>Bye'
      const { texts, ends } = heldOf(source, [source.indexOf(' &')], own)
      expect(texts).toEqual([
        { text: 'Hi Ada', own: 'Hi    ' },
        { text: 'Ada & Bea', own: '    &    ' },
        { text: 'Bye', own: 'Bye' }
      ])
      expect(ends).toEqual([{ text: 'Ada', own: '   ' }])
    })

    test('a reference in a value is none of it, though the HTML has the same one', () => {
      const source = '<b title="Q&amp;A &amp; more">'
      const own = `<b title="${' '.repeat(7)} &amp; more">`
      expect(heldOf(source, [], own).texts).toEqual([{ text: 'Q&A & more', own: '    & more' }])
    })

    test('a reference in a value ends a line of it, as it does one of the text', () => {
      const [source, own] = ['<p>Ada&#10;Bea&#xD; left</p>', `<p>${' '.repeat(16)} left</p>`]
      const held = { text: 'Ada\nBea\r left', own: '   \n   \r left' }
      expect(heldOf(source, [], own).texts).toEqual([held])
    })

    test('it is nothing, where all of the HTML is a value', () => {
      const { texts, ends } = heldOf('<b title="Open">Ada</b>', [18], '')
      expect(texts).toEqual([
        { text: 'Open', own: '' },
        { text: 'Ada', own: '' }
      ])
      expect(ends).toEqual([{ text: 'Ad', own: '' }])
    })

    test('it is told of each text that happy-dom parts too', () => {
      vi.stubGlobal('happyDOM', {})
      const [source, own] = ['Ada <3 Bea >Cid &amp; co', '    <3 Bea >    &amp; co']
      expect(heldOf(source, [], own).texts).toEqual([
        { text: 'Ada ', own: '    ' },
        { text: '3 Bea >Cid & co', own: '3 Bea >    & co' },
        { text: 'Ada ', own: '    ' },
        { text: ' Bea ', own: ' Bea ' },
        { text: 'Cid & co', own: '    & co' }
      ])
    })
  })

  describe('the starts of it that a page held before', () => {
    /** What follows each start, with no text a start may end in. */
    const next = `<i class="it's">5</i><!-- a "note" -->`

    test.each([
      { after: 'nothing', start: 'Ada', end: 'Ada' },
      { after: 'a tag', start: '<b>Hi</b>Ada', end: 'Ada' },
      { after: 'a value that ends no tag', start: '<b class="2 > 1">Ada', end: 'Ada' },
      { after: 'a comment', start: '<!-- a <b> -->Ada', end: 'Ada' },
      { after: 'a line break', start: 'Hi\nAda', end: 'Ada' },
      { after: 'the quote before a value', start: '<b title="Ada', end: 'Ada' },
      { after: 'that of one in single quotes', start: "<b title='Ada", end: 'Ada' },
      { after: 'the sign before one without quotes', start: '<b title=Ada', end: 'Ada' },
      { after: 'the start of a title', start: '<title>Use <b', end: 'Use <b' }
    ])('what one ends in after $after is given', ({ start, end }) => {
      const more = start.includes('<title') ? `></title>${next}` : ` and Bea">${next}`
      expect(held(start + more, [start.length]).ends).toEqual([end])
    })

    test.each([
      { in: 'the name of a tag', start: 'Ada<b' },
      { in: 'the name of an attribute', start: 'Ada<b cla' },
      { in: 'a value no reader is told', start: 'Ada<b class="a' }
    ])('one that ends in $in has none, and a tag after it may be text', ({ start }) => {
      expect(held('Ada<b class="a b">5</b>', [start.length])).toEqual({
        texts: ['Ada'],
        ends: [],
        takesTags: true
      })
    })

    test.each([
      { in: 'the sign before the name of a tag', source: 'Ada<b>5</b>', length: 4 },
      { in: 'an end tag', source: '<b>Ada</b>5', length: 9 },
      { in: 'a comment', source: 'Ada<!-- a > note -->5', length: 14 },
      { in: 'an instruction', source: 'Ada<?a b?>5', length: 6 },
      { in: 'a style', source: 'Ada<style>p { }</style>5', length: 12 }
    ])('one that ends in $in has none, and a tag after it is none', ({ source, length }) => {
      expect(held(source, [length])).toEqual({ texts: ['Ada'], ends: [], takesTags: false })
    })

    test('what one ends in before its first letter is not given', () => {
      expect(held('<b>5 Ada</b>', [4]).ends).toEqual([])
    })

    test('one that ends before a text ends in nothing of it', () => {
      expect(held('<b>Ada</b><i>Bea Cid</i>', [9]).ends).toEqual([])
    })

    test.each([
      { start: '<title>Ada', takesTags: true },
      { start: '<title>Ada</', takesTags: true },
      { start: '<title>Ada</title', takesTags: true },
      { start: '<title>Ada</title>', takesTags: false }
    ])('whether a tag after $start may be text: $takesTags', ({ start, takesTags }) => {
      expect(held('<title>Ada</title>5', [start.length]).takesTags).toBe(takesTags)
    })

    test('a reference one ends in is text until more of it comes', () => {
      expect(held('A &amp; B<br>', [5, 6, 7, 9]).ends).toEqual(['A &am', 'A &amp', 'A &', 'A & B'])
    })

    test.each([
      { lengths: [3, 9, 19], takesTags: true },
      { lengths: [9, 19], takesTags: true },
      { lengths: [3, 9], takesTags: true },
      { lengths: [3, 17, 19], takesTags: false }
    ])(
      'one of several after which a tag may be text is told: $lengths',
      ({ lengths, takesTags }) => {
        expect(held('Ada <b class="a">Bea</b><i>5</i>', lengths).takesTags).toBe(takesTags)
      }
    )

    test('each line a page holds of a start is one of the whole, or one the start ends in', () => {
      const source = [
        '<ul class=a><li>Fish and chips</li>\n<li title="2 > 1 or not">5 < 6 & it</li></ul>',
        '<a\n  href = "/open?a=1&b"\n  data-a=\'"\'>the file</a> you <!-- a -> <b>\n -->want',
        'R&D <BR/>the <my-tag.a>last</my-tag.a > one'
      ].join('')
      const linesOf = (texts: readonly string[]): string[] =>
        texts.flatMap(text => text.split('\n')).map(line => line.trim())
      const lengths = Array.from(source, (_, index) => index + 1)
      const { texts, ends } = held(source, lengths)
      const all = new Set(linesOf([...texts, ...ends]))
      const shown = lengths.flatMap(length => linesOf(textsOf(source.slice(0, length))))
      expect(new Set(shown).size).toBeGreaterThan(40)
      expect(shown.filter(line => !all.has(line))).toEqual([])
    })
  })
})
