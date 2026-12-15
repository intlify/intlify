import { describe, expect, test, vi } from 'vite-plus/test'

import { bindingFor, IntlifyError, MessageError } from '../../src/binding.ts'

import type { FailurePolicy, FormatContext, LocaleMessages, SlotValue } from '../../src/binding.ts'

/** The isolating characters around a value. */
const FSI = '\u2068'
const PDI = '\u2069'

/**
 * A value as a generated message inserts it: the text, or the
 * placeholder's fallback value after recording why it failed.
 *
 * @param value - The value as the binding gives it.
 * @param slot - The parameter's slot.
 * @param fallback - The placeholder's fallback value.
 * @param context - The call's format context.
 * @returns The value between its isolating characters.
 */
function shown(value: SlotValue, slot: number, fallback: string, context: FormatContext): string {
  if (typeof value === 'string') {
    return FSI + value + PDI
  }
  context.fail(value === undefined ? 'unresolved-variable' : 'bad-operand', slot)
  return FSI + fallback + PDI
}

/**
 * A variable option of markup as a generated parts function gives it: the
 * value, or `undefined` after recording a bad option.
 *
 * @param value - The value as the binding gives it.
 * @param slot - The parameter's slot.
 * @param context - The call's format context.
 * @returns The option's value, or `undefined`.
 */
function marked(
  value: SlotValue,
  slot: number,
  context: FormatContext
): string | number | undefined {
  if (value === undefined) {
    context.fail('unresolved-variable', slot)
  }
  if (typeof value === 'string' || typeof value === 'number') {
    return value
  }
  context.fail('bad-option', slot)
  return undefined
}

/**
 * A locale's module, as the build would generate it, by handle:
 *
 * 0. `Read the {#link href=|/docs|}guide{/link}, {$name}{#icon/}.`
 * 1. `Plain`, which no use assembles
 * 2. `{#link href=$url rel=nofollow}docs{/link}`
 * 3. `No markup here`
 * 4. `{#__proto__ constructor=|x|}a{/__proto__}{#constructor/}`
 * 5. A translation of `{#link}docs{/link}` that names `{#script}`, which
 *    a translation could not be imported with
 * 6. `{#b}bold {#i}both{/i}{/b} plain`
 * 7. `{$html}`
 * 8. A Store's `a{/b}c`, whose close markup closes nothing, which the
 *    build would refuse for an assembled message
 */
const module: LocaleMessages = {
  locale: 'en',
  parameters: [['name'], [], ['url'], [], [], [], [], ['html'], []],
  kinds: [['text'], [], ['text-or-number'], [], [], [], [], ['text'], []],
  messages: [null, () => 'Plain', null, null, null, null, null, null, null],
  parts: [
    (slots, context) => [
      'Read the ',
      [0, 'link', ['href', '/docs']],
      'guide',
      [1, 'link'],
      ', ',
      shown(slots[0], 0, '{$name}', context),
      [2, 'icon'],
      '.'
    ],
    null,
    (slots, context) => [
      [0, 'link', ['href', marked(slots[0], 0, context), 'rel', 'nofollow']],
      'docs',
      [1, 'link']
    ],
    () => ['No markup here'],
    () => [[0, '__proto__', ['constructor', 'x']], 'a', [1, '__proto__'], [2, 'constructor']],
    () => [[0, 'script'], 'docs', [1, 'script']],
    () => [[0, 'b'], 'bold ', [0, 'i'], 'both', [1, 'i'], [1, 'b'], ' plain'],
    (slots, context) => [shown(slots[0], 0, '{$html}', context)],
    () => ['a', [1, 'b'], 'c']
  ],
  markup: [
    ['icon', 'link'],
    null,
    ['link'],
    [],
    ['__proto__', 'constructor'],
    ['link'],
    ['b', 'i'],
    [],
    []
  ]
}

const strict: FailurePolicy = { errors: 'throw', onError: () => undefined }

/** What creates the element of one markup name. */
type Create = (options: Readonly<Record<string, string | number>>) => Element

/**
 * The function that creates an element named `name`, recording the
 * options of each call in `calls`.
 *
 * @param name - The element's tag name.
 * @param calls - Where each call's options are pushed.
 * @returns The function.
 */
function element(name: string, calls: Readonly<Record<string, string | number>>[] = []): Create {
  return options => {
    calls.push(options)
    return document.createElement(name)
  }
}

/**
 * The nodes of `fragment`, as each Text node's data or each element's tag
 * name and its children.
 *
 * @param node - The fragment or element.
 * @returns The tree.
 */
function tree(node: Node): unknown[] {
  return [...node.childNodes].map(child =>
    child.nodeType === Node.TEXT_NODE
      ? (child as Text).data
      : { [(child as Element).localName]: tree(child) }
  )
}

describe('nodes', () => {
  test('assembles text and values as Text nodes, and markup as the elements its functions create', () => {
    const binding = bindingFor(module, strict, 'UTC')
    const fragment = binding.nodes(
      binding.handles[0],
      0,
      { link: element('a'), icon: element('img') },
      { name: 'Ada' }
    )
    expect(fragment).toBeInstanceOf(DocumentFragment)
    // Each text run and each value is its own Text node, the value with its
    // isolating characters; a standalone markup's element is empty, and the
    // text after it follows it.
    expect(tree(fragment)).toEqual([
      'Read the ',
      { a: ['guide'] },
      ', ',
      `${FSI}Ada${PDI}`,
      { img: [] },
      '.'
    ])
    expect(fragment.textContent).toBe(`Read the guide, ${FSI}Ada${PDI}.`)
  })

  test("appends an element's content after the children its function gives it", () => {
    const binding = bindingFor(module, strict, 'UTC')
    const link = () => {
      const anchor = document.createElement('a')
      anchor.append(document.createElement('svg'))
      return anchor
    }
    const fragment = binding.nodes(
      binding.handles[0],
      0,
      { link, icon: element('img') },
      { name: 'Ada' }
    )
    expect(tree(fragment)[1]).toEqual({ a: [{ svg: [] }, 'guide'] })
  })

  test('nests the elements as the markup nests', () => {
    const binding = bindingFor(module, strict, 'UTC')
    const fragment = binding.nodes(binding.handles[6], 0, { b: element('b'), i: element('i') })
    expect(tree(fragment)).toEqual([{ b: ['bold ', { i: ['both'] }] }, ' plain'])
  })

  test('ignores a close markup that closes no element', () => {
    const binding = bindingFor(module, strict, 'UTC')
    const fragment = binding.nodes(binding.handles[8], 0, {})
    expect(tree(fragment)).toEqual(['a', 'c'])
  })

  test('assembles a message without markup into Text nodes only', () => {
    const binding = bindingFor(module, strict, 'UTC')
    const fragment = binding.nodes(binding.handles[3], 0, {})
    expect(tree(fragment)).toEqual(['No markup here'])
  })

  test("calls each function with the markup's options, frozen and without a prototype", () => {
    const binding = bindingFor(module, strict, 'UTC')
    const calls: Readonly<Record<string, string | number>>[] = []
    binding.nodes(binding.handles[2], 0, { link: element('a', calls) }, { url: 42 })
    expect(calls).toHaveLength(1)
    expect({ ...calls[0] }).toEqual({ href: 42, rel: 'nofollow' })
    expect(Object.getPrototypeOf(calls[0])).toBeNull()
    expect(Object.isFrozen(calls[0])).toBe(true)
  })

  test('leaves out an option whose value failed, and reports the failure', () => {
    const reported: MessageError[] = []
    const binding = bindingFor(module, { errors: 'report', onError: e => reported.push(e) }, 'UTC')
    const calls: Readonly<Record<string, string | number>>[] = []
    const fragment = binding.nodes(
      binding.handles[2],
      7,
      { link: element('a', calls) },
      { url: undefined }
    )
    expect(tree(fragment)).toEqual([{ a: ['docs'] }])
    expect(Object.keys(calls[0])).toEqual(['rel'])
    expect(reported.map(error => [error.type, error.parameter, error.use])).toEqual([
      ['unresolved-variable', 'url', 7],
      ['bad-option', 'url', 7]
    ])
  })

  test('throws a value failure under the strict entry before any element is created', () => {
    const binding = bindingFor(module, strict, 'UTC')
    const link = vi.fn<Create>(element('a'))
    expect(() => binding.nodes(binding.handles[2], 3, { link }, { url: undefined })).toThrow(
      MessageError
    )
    expect(link).not.toHaveBeenCalled()
  })

  test('parses no HTML in text or values', () => {
    const binding = bindingFor(module, strict, 'UTC')
    const html = '<img src=x onerror="alert(1)"><b>bold</b>'
    const fragment = binding.nodes(binding.handles[7], 0, {}, { html })
    expect(tree(fragment)).toEqual([`${FSI}${html}${PDI}`])
    expect(fragment.querySelector('img, b')).toBeNull()
  })

  test("treats markup named __proto__ and constructor as any other, by the elements' own data properties", () => {
    const binding = bindingFor(module, strict, 'UTC')
    const calls: Readonly<Record<string, string | number>>[] = []
    const elements = { ['__proto__']: element('span', calls), constructor: element('hr') }
    const fragment = binding.nodes(binding.handles[4], 0, elements)
    expect(tree(fragment)).toEqual([{ span: ['a'] }, { hr: [] }])
    expect(Object.getOwnPropertyNames(calls[0])).toEqual(['constructor'])
    // An object without its own `constructor` gives none: the inherited one
    // is never read.
    expect(() => binding.nodes(binding.handles[4], 0, { ['__proto__']: element('span') })).toThrow(
      'use 0: the elements give no function for the markup constructor'
    )
  })

  test('reads the elements only as own data properties', () => {
    const binding = bindingFor(module, strict, 'UTC')
    const get = vi.fn<() => Create>(() => element('a'))
    const accessor = Object.defineProperty({}, 'link', { get, enumerable: true })
    expect(() => binding.nodes(binding.handles[2], 0, accessor, { url: '/' })).toThrow(
      'use 0: the elements give no function for the markup link'
    )
    expect(get).not.toHaveBeenCalled()
    const inherited = Object.create({ link: element('a') }) as object
    expect(() => binding.nodes(binding.handles[2], 0, inherited, { url: '/' })).toThrow(
      'use 0: the elements give no function for the markup link'
    )
  })

  test('refuses markup the source message does not name, without reading the elements under it', () => {
    const binding = bindingFor(module, strict, 'UTC')
    const script = vi.fn<Create>(element('script'))
    expect(() => binding.nodes(binding.handles[5], 2, { link: element('a'), script })).toThrow(
      'use 2: the markup script is not one the source message names'
    )
    expect(script).not.toHaveBeenCalled()
  })

  test.each<{ kind: string; elements: () => unknown; reason: string }>([
    {
      kind: 'a value that is not a function',
      elements: () => ({ link: 'a', icon: element('img') }),
      reason: 'the elements give no function for the markup link'
    },
    {
      kind: 'a function that returns no element',
      elements: () => ({ link: () => document.createTextNode('a'), icon: element('img') }),
      reason: 'the function for the markup link returned no element'
    },
    {
      kind: 'a function that returns an object that only looks like an element',
      elements: () => ({
        link: () => ({ nodeType: 1, appendChild: () => undefined }),
        icon: element('img')
      }),
      reason: 'the function for the markup link returned no element'
    },
    {
      kind: 'a function that returns an element this call already placed',
      elements: () => {
        const shared = document.createElement('a')
        return { link: () => shared, icon: () => shared }
      },
      reason: 'the function for the markup icon returned an element this call already placed'
    },
    {
      kind: 'elements that are not an object',
      elements: () => null,
      reason: 'the elements are not an object'
    },
    {
      kind: 'elements that are text',
      elements: () => 'link',
      reason: 'the elements are not an object'
    },
    {
      kind: 'elements that are a function, whatever it holds',
      elements: () => Object.assign(() => undefined, { link: element('a'), icon: element('img') }),
      reason: 'the elements are not an object'
    }
  ])('fails under both entries for $kind', ({ elements, reason }) => {
    for (const errors of ['throw', 'report'] as const) {
      const onError = vi.fn<(error: MessageError) => void>()
      const binding = bindingFor(module, { errors, onError }, 'UTC')
      const call = () => binding.nodes(binding.handles[0], 4, elements(), { name: 'Ada' })
      expect(call).toThrow(IntlifyError)
      expect(call).toThrow(`use 4: ${reason}`)
      expect(onError).not.toHaveBeenCalled()
    }
  })

  test('passes on what a function throws', () => {
    const binding = bindingFor(module, strict, 'UTC')
    const thrown = new RangeError('no link here')
    const link = () => {
      throw thrown
    }
    expect(() =>
      binding.nodes(binding.handles[0], 0, { link, icon: element('img') }, { name: 'Ada' })
    ).toThrow(thrown)
  })

  test('lets a function format again while its call assembles', () => {
    const reported: MessageError[] = []
    const binding = bindingFor(module, { errors: 'report', onError: e => reported.push(e) }, 'UTC')
    const link = () => {
      const anchor = document.createElement('a')
      anchor.title = binding.format(binding.handles[1], 9)
      return anchor
    }
    const fragment = binding.nodes(binding.handles[2], 5, { link }, { url: true })
    expect((fragment.firstChild as HTMLAnchorElement).title).toBe('Plain')
    expect(reported.map(error => [error.type, error.use])).toEqual([['bad-option', 5]])
  })
})
