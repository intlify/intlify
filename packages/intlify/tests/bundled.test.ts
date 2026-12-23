import { parseAst } from 'vite'
import { describe, expect, test, vi } from 'vite-plus/test'

import { constantsOf, heldIn, UNKNOWN } from '../src/bundled.ts'

import type { Chunk, ModuleReader } from '../src/bundled.ts'

/** A module of a build. */
type Built = {
  /** Its code, as every plugin left it. */
  readonly code?: string | null
  /** The modules that import it. */
  readonly importers?: readonly string[]
  /** Its code in the bundle, where a chunk names the module. */
  readonly rendered?: string | null
}

/**
 * A build, as its tool tells of it.
 *
 * @param modules - The modules it read, by their IDs.
 * @returns The build tool, and the chunks of the bundle.
 */
function buildOf(modules: Readonly<Record<string, Built>>): [ModuleReader, Chunk[]] {
  const rendered = Object.entries(modules)
    .filter(([, module]) => 'rendered' in module)
    .map(([id, { rendered: code = null }]) => [id, { renderedLength: code?.length ?? 1, code }])
  const reader = {
    meta: { rolldownVersion: '1.0.0' },
    getModuleInfo: (id: string) =>
      id in modules ? { code: modules[id]?.code, importers: modules[id]?.importers ?? [] } : null,
    parse: parseAst
  }
  return [reader, [{ modules: {} }, { modules: Object.fromEntries(rendered) }]]
}

/** What a build gives as `import.meta.env`. */
const PRODUCTION = { BASE_URL: '/app/', DEV: false, MODE: 'production', PROD: true }

/**
 * Whether the bundle of a build holds what `label.ts` says.
 *
 * @param modules - The modules the build read, by their IDs.
 * @param env - What the build gives as `import.meta.env`.
 * @returns Whether it does.
 */
function isLabelHeld(modules: Readonly<Record<string, Built>>, env = PRODUCTION): boolean {
  return heldIn(...buildOf(modules), env)('label.ts')
}

const LABEL = { code: "export const label = 'OK'", importers: ['main.ts'] }
const IMPORT = "import { label } from './label.ts'"
const MAIN = `${IMPORT}\ntitle(label)`
/** Code that writes the text of the constant itself, and that a bundler leaves out. */
const LEFT_OUT = "if (import.meta.env.DEV) log('OK')"
/** Code that uses the constant, and that a bundler leaves out. */
const UNUSED = 'if (import.meta.env.DEV) log(label)'

describe('heldIn', () => {
  test('a bundle holds a module a chunk has code of', () => {
    const code = 'export const start = () => 1'
    expect(isLabelHeld({ 'label.ts': { code, rendered: 'const start = () => 1' } })).toBe(true)
  })

  test('a bundle holds nothing of a module no chunk has code of', () => {
    const label = { code: "export const start = () => 'OK'", importers: ['main.ts'] }
    const main = { code: MAIN, rendered: 'title("OK")' }
    expect(isLabelHeld({ 'label.ts': label, 'main.ts': main })).toBe(false)
    expect(isLabelHeld({ 'label.ts': { ...label, rendered: '' }, 'main.ts': main })).toBe(false)
  })

  test('a module without a constant is left out, whatever is known of what imports it', () => {
    const label = { code: "export const start = () => 'OK'", importers: ['main.ts'] }
    const main = { code: null, rendered: 'title("OK")' }
    expect(isLabelHeld({ 'label.ts': label, 'main.ts': main })).toBe(false)
  })

  test('a bundle holds a constant written into the module that uses it', () => {
    const main = { code: MAIN, rendered: 'title("OK")' }
    expect(isLabelHeld({ 'label.ts': LABEL, 'main.ts': main })).toBe(true)
  })

  test('a bundler that writes no constant into another module leaves a module out', () => {
    const main = { code: MAIN, rendered: 'title("OK")' }
    const [reader, chunks] = buildOf({ 'label.ts': LABEL, 'main.ts': main })
    expect(heldIn({ ...reader, meta: {} }, chunks, PRODUCTION)('label.ts')).toBe(false)
  })

  test('a bundle holds nothing of a constant that only what it leaves out uses', () => {
    const main = { code: `${MAIN}\nstart()`, rendered: 'start()' }
    expect(isLabelHeld({ 'label.ts': LABEL, 'main.ts': main })).toBe(false)
  })

  test('a bundle holds nothing of a constant that only a module it leaves out uses', () => {
    expect(isLabelHeld({ 'label.ts': LABEL, 'main.ts': { code: MAIN } })).toBe(false)
  })

  test('the same text in a module that does not import it is not its', () => {
    const main = { code: `${MAIN}\nstart()`, rendered: 'start()' }
    const other = { code: 'title(word)', rendered: 'title("OK")' }
    expect(isLabelHeld({ 'label.ts': LABEL, 'main.ts': main, 'other.ts': other })).toBe(false)
  })

  test('another text in the module that imports it is not its', () => {
    const main = { code: MAIN, rendered: 'title("OK then")' }
    expect(isLabelHeld({ 'label.ts': LABEL, 'main.ts': main })).toBe(false)
  })

  test.each([
    ['a string', "title('OK')", 'title("OK")'],
    ['a template', 'title(`OK`)', 'title(`OK`)'],
    ['a part of a template', 'title(`OK${count}`)', 'title(`OK${count}`)']
  ])('the same text the module that imports it writes as %s is not its', (_kind, own, rendered) => {
    const main = { code: `${IMPORT}\n${UNUSED}\n${own}`, rendered }
    expect(isLabelHeld({ 'label.ts': LABEL, 'main.ts': main })).toBe(false)
  })

  test.each([
    ['a branch', 'if (import.meta.env.DEV) log(label)'],
    ['another branch', 'if (import.meta.env.PROD) start()\nelse log(label)'],
    ['a choice', 'start(import.meta.env.DEV ? label : 1)'],
    ['another choice', 'start(import.meta.env.PROD ? 1 : label)'],
    ['what follows a condition', 'import.meta.env.DEV && log(label)'],
    ['what a condition replaces', 'import.meta.env.PROD || log(label)'],
    ['a branch of what is not so', 'if (!import.meta.env.PROD) log(label)'],
    ['a branch of a condition the build wrote', 'if (false) log(label)'],
    ['a branch of another mode', "if (import.meta.env.MODE === 'development') log(label)"],
    ['a branch of what is not its mode', "if (import.meta.env.MODE !== 'production') log(label)"],
    ['a branch of two conditions', 'if (import.meta.env.DEV && isOpen) log(label)'],
    ['a branch of either of two', 'if (import.meta.env.DEV || !import.meta.env.PROD) log(label)'],
    ['a branch of a chosen condition', 'if (import.meta.env.DEV ? isOpen : false) log(label)'],
    ['what a value of the build replaces', 'start(import.meta.env.MODE ?? label)'],
    ['a function nothing calls', 'function debug() { log(label) }'],
    ['a value nothing calls', 'const debug = () => log(label)'],
    ['a function of a list of variables', 'let on = 1, debug = function () { log(label) }'],
    [
      'a function a branch calls',
      'const debug = () => log(label)\nif (import.meta.env.DEV) debug()'
    ]
  ])('a constant is not held by %s that a production build never runs', (_kind, use) => {
    const main = { code: `${IMPORT}\n${use}\ntitle('OK')`, rendered: 'title("OK")' }
    expect(isLabelHeld({ 'label.ts': LABEL, 'main.ts': main })).toBe(false)
  })

  test.each([
    ['a branch', 'if (import.meta.env.PROD) title(label)'],
    ['another branch', 'if (import.meta.env.DEV) start()\nelse title(label)'],
    ['a choice', 'title(import.meta.env.PROD ? label : 1)'],
    ['another choice', 'title(import.meta.env.DEV ? 1 : label)'],
    ['what follows a condition', 'import.meta.env.PROD && title(label)'],
    ['what a condition replaces', 'import.meta.env.DEV || title(label)'],
    ['a sum with a condition', 'title(import.meta.env.DEV + label)'],
    ['a branch of what is not so', 'if (!import.meta.env.DEV) title(label)'],
    ['a branch of any other condition', 'if (isDevelopment) title(label)'],
    ['a branch of what is not so of another', 'if (!isDevelopment) title(label)'],
    ['another branch of that', 'if (!isDevelopment) start()\nelse title(label)'],
    ['a branch of what has no value', 'if (void import.meta.env.DEV) start()\nelse title(label)'],
    ['a branch of another value of the build', 'if (import.meta.env.VITE_DEV) title(label)'],
    ['a branch of a value of the build it looks up', 'if (import.meta.env[DEV]) title(label)'],
    ['a branch for a server', 'if (import.meta.env.SSR) title(label)'],
    ['a branch for a browser', 'if (!import.meta.env.SSR) title(label)'],
    ['a branch of its mode', "if (import.meta.env.MODE === 'production') title(label)"],
    ['a branch of what looks like it', "if (import.meta.env.MODE == 'production') title(label)"],
    ['another branch of that', "if (import.meta.env.MODE == 'x') start()\nelse title(label)"],
    ['a branch of one of two conditions', 'if (import.meta.env.PROD && isOpen) title(label)'],
    ['a branch of a condition or another', 'if (import.meta.env.DEV || isOpen) title(label)'],
    ['a branch of another or a condition', 'if (isOpen || import.meta.env.DEV) title(label)'],
    ['a branch of a condition not known', 'if (isOpen ? false : false) title(label)'],
    ['what stands for nothing', 'title(null ?? label)'],
    ['a condition', 'if (title(label)) start()'],
    ['a case', 'switch (false) { case import.meta.env.DEV: title(label) }'],
    ['a function that is called', 'function show() { title(label) }\nshow()'],
    ['a value that is called', 'const show = () => title(label)\nshow()'],
    [
      'a function that one that is called calls',
      'start(b)\nconst a = () => title(label), b = () => a()'
    ],
    ['a function an export lists', 'function show() { title(label) }\nexport { show }'],
    ['a function it exports', 'export function show() { title(label) }'],
    ['a value it exports', 'export const show = () => title(label)'],
    ['its default export', 'export default function show() { title(label) }']
  ])('a constant is held by %s that a production build may run', (_kind, use) => {
    const main = { code: `${IMPORT}\n${LEFT_OUT}\n${use}`, rendered: 'title("OK")' }
    expect(isLabelHeld({ 'label.ts': LABEL, 'main.ts': main })).toBe(true)
  })

  test('a build that is not for production runs what only development does', () => {
    const used = { code: `${IMPORT}\n${UNUSED}`, rendered: 'log("OK")' }
    const env = { ...PRODUCTION, DEV: true, PROD: false }
    expect(isLabelHeld({ 'label.ts': LABEL, 'main.ts': used }, env)).toBe(true)
    const code = `${IMPORT}\nif (import.meta.env.PROD) title(label)\nlog('OK')`
    const unused = { code, rendered: 'log("OK")' }
    expect(isLabelHeld({ 'label.ts': LABEL, 'main.ts': unused }, env)).toBe(false)
  })

  test.each([
    ['a property it reads', 'start(main.label)'],
    ['a property of what a call gives', 'start(main().label)'],
    ['a property it sets', 'main.label = 1'],
    ['a key', 'start({ label: 1 })'],
    ['a method', 'start(class { label() {} })'],
    ['a field', 'start(class { label = 1 })'],
    ['a name for others', 'const own = 1\nexport { own as label }'],
    ["a name for another module's export", "export { own as label } from './own.ts'"],
    ['a name for all of another module', "export * as label from './own.ts'"]
  ])('%s is no use of a constant with its name', (_kind, own) => {
    const main = { code: `${IMPORT}\n${own}\ntitle('OK')`, rendered: 'title("OK")' }
    expect(isLabelHeld({ 'label.ts': LABEL, 'main.ts': main })).toBe(false)
  })

  test.each([
    ['a property it reads by it', 'title(main[label])'],
    ['a key that it is', 'title({ [label]: 1 })'],
    ['a key and its value', 'title({ label })'],
    ['a method it names', 'title(class { [label]() {} })'],
    ['a method of it', 'title(label.trim())'],
    ['the value of a field', 'title(class { text = label })']
  ])('%s is a use of a constant', (_kind, own) => {
    const main = { code: `${IMPORT}\n${LEFT_OUT}\n${own}`, rendered: 'title("OK")' }
    expect(isLabelHeld({ 'label.ts': LABEL, 'main.ts': main })).toBe(true)
  })

  test.each([
    ['another name', "import { label as word } from './label.ts'\ntitle(word)"],
    ['a namespace', "import * as all from './label.ts'\ntitle(all.label)"],
    ['a namespace, for a part of it', "import * as all from './label.ts'\ntitle(all.label.trim())"],
    ['a namespace, in quotes', "import * as all from './label.ts'\ntitle(all['label'])"],
    ['a namespace as a whole', "import * as all from './label.ts'\ntitle(all)"],
    ['a namespace it looks into', "import * as all from './label.ts'\ntitle(all[name])"],
    ['a namespace in a list', "import * as all from './label.ts'\ntitle((0, all).label)"],
    ['a namespace it takes apart', "import * as all from './label.ts'\nconst { label } = all"],
    ['the default name', "import word from './label.ts'\ntitle(word)"],
    ['the default name, listed', "import { default as word } from './label.ts'\ntitle(word)"],
    ['a name in quotes', "import { 'the label' as word } from './label.ts'\ntitle(word)"],
    ['one name beside the default', "import word, { label } from './label.ts'\ntitle(label)"]
  ])('a constant is known where a module imports it by %s', (_kind, code) => {
    const label = `${LABEL.code}\nexport { label as default, label as 'the label' }`
    const main = { code: `${LEFT_OUT}\n${code}`, rendered: 'title("OK")' }
    expect(isLabelHeld({ 'label.ts': { ...LABEL, code: label }, 'main.ts': main })).toBe(true)
  })

  test.each([
    ['name', "import { label, word } from './label.ts'\ntitle(word)"],
    ['member of its namespace', "import * as all from './label.ts'\ntitle(all.word)"],
    ['part of that', "import * as all from './label.ts'\ntitle(all.word.label)"],
    ['name with that member', "import * as all from './label.ts'\ntitle(main.all.label)"]
  ])('a module that uses another %s uses no constant', (_kind, code) => {
    const main = { code: `${code}\ntitle('OK')`, rendered: 'title(word)\ntitle("OK")' }
    expect(isLabelHeld({ 'label.ts': LABEL, 'main.ts': main })).toBe(false)
  })

  test('a text two modules export is of the one that is used', () => {
    const own = "import { word } from './other.ts'\ntitle(word)"
    const [reader, chunks] = buildOf({
      'label.ts': LABEL,
      'other.ts': { code: "export const word = 'OK'", importers: ['main.ts'] },
      'main.ts': { code: `${IMPORT}\n${UNUSED}\n${own}`, rendered: 'title("OK")' }
    })
    expect(['label.ts', 'other.ts'].filter(heldIn(reader, chunks, PRODUCTION))).toEqual([
      'other.ts'
    ])
  })

  test('a bundle holds a module of several constants when it holds one of them', () => {
    const label = { ...LABEL, code: "export const dev = 'Dev'\nexport const label = 'OK'" }
    const main = { code: MAIN, rendered: 'title("OK")' }
    expect(isLabelHeld({ 'label.ts': label, 'main.ts': main })).toBe(true)
  })

  test('a bundle holds a constant written into any module that imports it', () => {
    const label = { ...LABEL, importers: ['main.ts', 'other.ts'] }
    const main = { code: MAIN, rendered: 'start()' }
    const other = { code: MAIN, rendered: 'title("OK")' }
    expect(isLabelHeld({ 'label.ts': label, 'main.ts': main, 'other.ts': other })).toBe(true)
  })

  test('a constant is known by way of a module the bundle leaves out', () => {
    const label = { ...LABEL, importers: ['index.ts'] }
    const index = { code: "export * from './label.ts'", importers: ['main.ts'] }
    const main = { code: MAIN, rendered: 'title("OK")' }
    expect(isLabelHeld({ 'label.ts': label, 'index.ts': index, 'main.ts': main })).toBe(true)
  })

  test.each([
    ['all of its exports', "export * from './label.ts'", 'label'],
    ['the name', "export { label } from './label.ts'", 'label'],
    ['the name as another', "export { label as word } from './label.ts'", 'word'],
    ['the name it imports', `${IMPORT}\nexport { label }`, 'label'],
    ['the name it imports as another', `${IMPORT}\nexport { label as word }`, 'word'],
    ['a name of its own for it', `${IMPORT}\nexport const word = label`, 'word'],
    ['a name that it lists', `${IMPORT}\nconst own = label\nexport { own as word }`, 'word'],
    ['it as the default', `${IMPORT}\nexport default label`, 'default'],
    ['it or another', `${IMPORT}\nexport const word = ok ? label : ''`, 'word'],
    [
      'a part of the namespace',
      "import * as a from './label.ts'\nexport const word = a.label",
      'word'
    ]
  ])('a constant is known by way of a module that exports %s', (_kind, code, name) => {
    const label = { ...LABEL, importers: ['index.ts'] }
    const index = { code: `${code}\nstart()`, importers: ['main.ts'], rendered: 'start()' }
    const own = `import { ${name} as label } from './index.ts'\n${LEFT_OUT}\ntitle(label)`
    const main = { code: own, rendered: 'title("OK")' }
    expect(isLabelHeld({ 'label.ts': label, 'index.ts': index, 'main.ts': main })).toBe(true)
  })

  test.each([
    ['imports', "import * as all from './label.ts'\nexport { all }"],
    ['exports', "export * as all from './label.ts'"]
  ])('a constant is known by way of a namespace a module %s', (_kind, code) => {
    const label = { ...LABEL, importers: ['index.ts'] }
    const index = { code, importers: ['main.ts'] }
    const own = `import { all } from './index.ts'\n${LEFT_OUT}\ntitle(all.label)`
    const main = { code: own, rendered: 'title("OK")' }
    expect(isLabelHeld({ 'label.ts': label, 'index.ts': index, 'main.ts': main })).toBe(true)
  })

  test('each constant of a namespace is known, whichever way it comes', () => {
    const label = {
      code: "export const a = 'A'\nexport const b = 'OK'",
      importers: ['a.ts', 'b.ts']
    }
    const main = "import { all } from './page.ts'\ntitle(all.b)"
    expect(
      isLabelHeld({
        'label.ts': label,
        'a.ts': { code: "export { a } from './label.ts'", importers: ['index.ts'] },
        'b.ts': { code: "export { b } from './label.ts'", importers: ['index.ts'] },
        'index.ts': {
          code: "export * from './a.ts'\nexport * from './b.ts'",
          importers: ['page.ts']
        },
        'page.ts': { code: "export * as all from './index.ts'", importers: ['main.ts'] },
        'main.ts': { code: main, rendered: 'title("OK")' }
      })
    ).toBe(true)
  })

  test.each([
    ['its name', "export { label } from './label.ts'", '{ label: () => "OK" }'],
    ['another name', "export { label as word } from './label.ts'", '{ word: () => "OK" }'],
    ['a name in quotes', "export { label as 'a b' } from './label.ts'", '{ "a b": () => "OK" }'],
    ['all of its names', "export * from './label.ts'", '{ start: () => start, label: () => "OK" }']
  ])(
    'a constant is held by a namespace of a module that passes it on by %s',
    (_kind, code, all) => {
      const label = { ...LABEL, importers: ['index.ts'] }
      const index = { code, importers: ['main.ts'], rendered: `const index = give(${all})` }
      const own = "import * as index from './index.ts'\nexport const words = index"
      const main = { code: own, rendered: 'const words = index' }
      expect(isLabelHeld({ 'label.ts': label, 'index.ts': index, 'main.ts': main })).toBe(true)
    }
  )

  test('a constant whose text is not known is held by a namespace of a module that passes it on', () => {
    const label = { code: "export const label = 'ok'.toUpperCase()", importers: ['index.ts'] }
    const index = { code: "export * from './label.ts'", rendered: 'give({ label: () => "OK" })' }
    expect(isLabelHeld({ 'label.ts': label, 'index.ts': index })).toBe(true)
  })

  test.each([
    ['a namespace that gives another text by its name', 'give({ label: () => "No" })'],
    ['a namespace that gives its text by another name', 'give({ word: () => "OK" })'],
    ['an object with its name', 'give({ label: "OK" })'],
    ['a class with its name', 'give(class { label = () => "OK" })']
  ])('a constant is not held by %s, in a module that passes it on', (_kind, rendered) => {
    const label = { ...LABEL, importers: ['index.ts'] }
    const index = { code: "export * from './label.ts'", rendered }
    expect(isLabelHeld({ 'label.ts': label, 'index.ts': index })).toBe(false)
  })

  /**
   * Modules that each export the namespace of the one before, from that of
   * `label.ts` on, and one that uses the last.
   *
   * @param count - How many namespaces, each in another, there are.
   * @param member - The member of the innermost that is used.
   * @returns The modules, by their IDs.
   */
  function nested(count: number, member: string): Record<string, Built> {
    const names = Array.from({ length: count }, (_, index) => `n${index}`)
    const modules = names.map((name, index) => [
      `${name}.ts`,
      {
        code: `export * as ${name} from './${names[index - 1] ?? 'label'}.ts'`,
        importers: [`${names[index + 1] ?? 'main'}.ts`]
      }
    ])
    const [last] = names.toReversed()
    const use = [...names.toReversed(), member].join('.')
    return {
      'label.ts': { ...LABEL, importers: ['n0.ts'] },
      ...(Object.fromEntries(modules) as Record<string, Built>),
      'main.ts': {
        code: `import { ${last} } from './${last}.ts'\ntitle(${use})\nstart('OK')`,
        rendered: `title(${use})\nstart("OK")`
      }
    }
  }

  test.each([1, 2, 3, 4, 5, 60])('a constant is known in %i namespaces, each in another', count => {
    expect(isLabelHeld(nested(count, 'label'))).toBe(true)
  })

  test('another member of the innermost of some namespaces is no constant', () => {
    expect(isLabelHeld(nested(4, 'word'))).toBe(false)
  })

  test('a member of the innermost of too many namespaces is taken to be the constant', () => {
    expect(isLabelHeld(nested(5, 'word'))).toBe(true)
  })

  test.each([
    ['uses', 'title(all.label)', true],
    ['uses, by way of itself', 'title(all.all.label)', true],
    ['leaves out', "if (import.meta.env.DEV) log(all.label)\nstart('OK')", false]
  ])(
    'a constant is known in a namespace of its own module that the bundle %s',
    (_kind, use, held) => {
      const label = {
        code: `${LABEL.code}\nexport * as all from './label.ts'`,
        importers: ['label.ts', 'main.ts']
      }
      const main = { code: `import { all } from './label.ts'\n${use}`, rendered: 'title("OK")' }
      expect(isLabelHeld({ 'label.ts': label, 'main.ts': main })).toBe(held)
    }
  )

  test.each([
    ['nothing', `${IMPORT}\nstart(label)`],
    ['a value of its own', `${IMPORT}\nexport const word = 'OK'`],
    ['a name of its own', `${IMPORT}\nconst word = 'OK'\nexport { word }`],
    ['what the build gives', `${IMPORT}\nexport const word = import.meta.env.VITE_WORD`],
    ['a function', `${IMPORT}\nexport const word = () => label`],
    ['what another gives', `${IMPORT}\nexport { word } from './own.ts'\nconst same = label`],
    ['all that another gives as one', "export * as other from './label.ts'"]
  ])('no constant comes by way of a module that exports %s', (_kind, code) => {
    const label = { ...LABEL, importers: ['page.ts'] }
    const page = { code, importers: ['main.ts'], rendered: 'start()' }
    const main = {
      code: "import { word } from './page.ts'\ntitle(word)",
      rendered: 'title("OK")'
    }
    expect(isLabelHeld({ 'label.ts': label, 'page.ts': page, 'main.ts': main })).toBe(false)
  })

  test('a name that a module only imports is given to none that lists its own exports', () => {
    const label = { ...LABEL, importers: ['page.ts'] }
    const page = { code: `${MAIN}\nexport const word = 1`, importers: ['main.ts'] }
    const code = "import { word } from './page.ts'\ntitle(word)\nexport { word }"
    const main = { code, rendered: 'title(1)\nstart("OK")' }
    expect(isLabelHeld({ 'label.ts': label, 'page.ts': page, 'main.ts': main })).toBe(false)
  })

  test('a name of its own that a module exports is not the constant with that name', () => {
    const label = { ...LABEL, importers: ['page.ts'] }
    const page = {
      code: "import './label.ts'\nconst label = 1\nexport { label }",
      importers: ['main.ts']
    }
    const main = { code: MAIN, rendered: 'title("OK")' }
    expect(isLabelHeld({ 'label.ts': label, 'page.ts': page, 'main.ts': main })).toBe(false)
  })

  test('a constant is known by way of any module that passes it on by its name', () => {
    const label = { ...LABEL, importers: ['a.ts', 'b.ts'] }
    const code = "export * from './label.ts'"
    expect(
      isLabelHeld({
        'label.ts': label,
        'a.ts': { code, importers: ['page.ts'] },
        'b.ts': { code, importers: ['main.ts'] },
        'page.ts': { code: MAIN, rendered: 'start()' },
        'main.ts': { code: MAIN, rendered: 'title("OK")' }
      })
    ).toBe(true)
  })

  test('each constant that a module chooses among is known, whichever way it comes', () => {
    const label = {
      code: "export const a = 'A'\nexport const b = 'OK'",
      importers: ['a.ts', 'b.ts']
    }
    const main =
      "import { a } from './a.ts'\nimport { b } from './b.ts'\nexport const any = ok ? a : b"
    expect(
      isLabelHeld({
        'label.ts': label,
        'a.ts': { code: "export { a } from './label.ts'", importers: ['main.ts'] },
        'b.ts': { code: "export { b } from './label.ts'", importers: ['main.ts'] },
        'main.ts': { code: main, importers: ['page.ts'] },
        'page.ts': { code: "import { any } from './main.ts'\ntitle(any)", rendered: 'title("OK")' }
      })
    ).toBe(true)
  })

  test('a name is known by each value that comes by it', () => {
    const main =
      "import { a as x } from './a.ts'\nimport { a as y } from './b.ts'\nexport { y as any }"
    expect(
      isLabelHeld({
        'label.ts': {
          code: "export const a = 'A'\nexport const b = 'OK'",
          importers: ['a.ts', 'b.ts']
        },
        'a.ts': { code: "export { a } from './label.ts'", importers: ['main.ts'] },
        'b.ts': { code: "export { b as a } from './label.ts'", importers: ['main.ts'] },
        'main.ts': { code: main, importers: ['page.ts'] },
        'page.ts': { code: "import { any } from './main.ts'\ntitle(any)", rendered: 'title("OK")' }
      })
    ).toBe(true)
  })

  test('a constant whose text is not known is held by any code that may run', () => {
    const label = { ...LABEL, code: "export const label = 'ok'.toUpperCase()" }
    const main = { code: `${MAIN}\nstart('OK')`, rendered: 'title("OK")\nstart("OK")' }
    expect(isLabelHeld({ 'label.ts': label, 'main.ts': main })).toBe(true)
  })

  test('a constant whose text is not known is not held by code that a build never runs', () => {
    const label = { ...LABEL, code: "export const label = 'ok'.toUpperCase()" }
    const main = { code: `${IMPORT}\n${UNUSED}\nstart('OK')`, rendered: 'start("OK")' }
    expect(isLabelHeld({ 'label.ts': label, 'main.ts': main })).toBe(false)
  })

  test('a constant whose text is not known is not held by a module the bundle leaves out', () => {
    const label = { ...LABEL, code: "export const label = 'ok'.toUpperCase()" }
    expect(isLabelHeld({ 'label.ts': label, 'main.ts': { code: MAIN } })).toBe(false)
  })

  test('modules that import each other are each asked of once', () => {
    const label = { ...LABEL, importers: ['a.ts'] }
    const a = { code: "export * from './label.ts'\nexport * from './b.ts'", importers: ['b.ts'] }
    const b = { code: "export * from './a.ts'", importers: ['a.ts'] }
    expect(isLabelHeld({ 'label.ts': label, 'a.ts': a, 'b.ts': b })).toBe(false)
  })

  test.each([
    ['whose code is not known', { code: null }],
    ['whose code the build tool does not give', {}],
    ['that cannot be parsed', { code: 'export const label = <b />' }]
  ])('a module %s is taken to be held', (_kind, label) => {
    expect(isLabelHeld({ 'label.ts': label })).toBe(true)
  })

  test.each([
    ['whose code is not known', { code: null, rendered: 'start()' }],
    ['whose code in the bundle is not known', { code: MAIN, rendered: null }],
    ['that cannot be parsed', { code: 'title(<b />)', rendered: 'start()' }]
  ])('a constant is taken to be held when a module imports it %s', (_kind, main) => {
    expect(isLabelHeld({ 'label.ts': LABEL, 'main.ts': main })).toBe(true)
  })

  test('a bundle tells of each module it is asked of, and reads what imports them once', () => {
    const importers = ['main.ts']
    const imports = ['a', 'b', 'c'].map(name => `import { ${name} } from './${name}.ts'\n`).join('')
    const [reader, chunks] = buildOf({
      'a.ts': { code: "export const a = 'Save'", importers },
      'b.ts': { code: "export const b = 'Undo'", importers },
      'c.ts': { code: "export const c = 'Close'", importers },
      'main.ts': { code: `${imports}title(c)\ntitle(a)`, rendered: 'title("Close")\ntitle("Save")' }
    })
    const parse = vi.spyOn(reader, 'parse')
    expect(['a.ts', 'b.ts', 'c.ts'].filter(heldIn(reader, chunks, PRODUCTION))).toEqual([
      'a.ts',
      'c.ts'
    ])
    // Each of the three, and the code of the fourth before and in the bundle.
    expect(parse).toHaveBeenCalledTimes(5)
  })
})

/**
 * The constants of a module's code.
 *
 * @param code - The code.
 * @returns What each may be, by its name.
 */
function constantsIn(code: string): Record<string, unknown> {
  const env = new Map(Object.entries(PRODUCTION))
  return Object.fromEntries(constantsOf(parseAst(code), new Map([['env', env]])))
}

describe('constantsOf', () => {
  test.each([
    ['a constant', "export const label = 'OK'"],
    ['a variable', "export let label = 'OK'"],
    ['one of several', "export const count = 1, label = 'OK'"],
    ['a name listed', "const label = 'OK'\nexport { label }"],
    ['a name listed under another', "const word = 'OK'\nexport { word as label }"],
    ['a name declared after its export', "export { label }\nconst label = 'OK'"],
    ['a name of a name', "const word = 'OK'\nconst same = word\nexport { same as label }"],
    ['a template', 'export const label = `OK`'],
    ['a default for nothing', "export const label = null ?? 'OK'"],
    ['a default for a string without a letter', "export const label = '' || 'OK'"],
    ['what a condition gives', "export const label = 1 && 'OK'"],
    ['what a condition chooses', "export const label = import.meta.env.PROD ? 'OK' : 'x'"],
    ['what another chooses', "export const label = import.meta.env.DEV ? 'x' : 'OK'"],
    ['a choice by the mode', "export const label = import.meta.env.MODE === 'x' ? 'x' : 'OK'"],
    ['a choice by a name', "const isShort = false\nexport const label = isShort ? 'x' : 'OK'"],
    [
      'a constant beside what it takes apart',
      "const { a } = globalThis\nexport const label = 'OK'"
    ],
    ['a constant beside a default', "export const label = 'OK'\nexport default 1"]
  ])('%s with a letter is text', (_kind, code) => {
    expect(constantsIn(code)).toEqual({ label: 'OK' })
  })

  test.each([
    ['a value', "export default 'OK'"],
    ['a name', "const label = 'OK'\nexport default label"],
    ['a name listed', "const label = 'OK'\nexport { label as default }"]
  ])('%s that is the default export is text', (_kind, code) => {
    expect(constantsIn(code)).toEqual({ default: 'OK' })
  })

  test.each([
    ['a template of several lines', 'export const label = `One\\ntwo`', { label: 'One\ntwo' }],
    ['text in another script', "export const label = '保存'", { label: '保存' }],
    ['two constants', "export const a = 'A'\nexport const b = 'B'", { a: 'A', b: 'B' }],
    ['a name in quotes', "const a = 'A'\nexport { a as 'the label' }", { 'the label': 'A' }],
    ['what the build gives', 'export const base = import.meta.env.BASE_URL', { base: '/app/' }],
    [
      'what it gives by a name',
      "export const base = import.meta.env['MODE']",
      { base: 'production' }
    ]
  ])('%s is read as it is written', (_kind, code, constants) => {
    expect(constantsIn(code)).toEqual(constants)
  })

  test.each([
    ['a method of a string', "export const label = 'ok'.toUpperCase()"],
    ['a method of a name', "const word = 'ok'\nexport const label = word.toUpperCase()"],
    ['a method of a template', 'export const label = `ok`.toUpperCase()'],
    ['a template that holds a value', "export const label = `To ${'OK'}!`"],
    ['a sum that ends in text', "export const label = 1 + ' OK'"],
    ['a sum that starts with text', "export const label = 'No. ' + 1"],
    ['a sum of names', "const a = 'It is'\nconst b = 1\nexport const label = a + b"],
    ['a choice by what is not known', "export const label = globalThis.short ? '1' : 'OK'"],
    ['a choice by a comparison', "export const label = globalThis.kind === 'a' ? 'A' : 'B'"],
    ['a default for what is not known', "export const label = globalThis.label || 'OK'"],
    ['a default for an import', "import { name } from './own'\nexport const label = name || 'OK'"],
    ['what a condition that is not known gives', "export const label = globalThis.on && 'OK'"],
    [
      'a default for a value it does not give',
      "export const label = import.meta.env.VITE_A ?? 'OK'"
    ],
    ['the last of a list', "export const label = (0, 'OK')"],
    ['what a name nothing here declares is', 'export const label = __NAME__'],
    ['a member of that', 'export const label = app.config.name'],
    ['what the build does not give', 'export const label = import.meta.env.VITE_NAME'],
    ['a member by a name that is not known', 'export const label = import.meta.env[name]']
  ])('%s may be any text', (_kind, code) => {
    expect(constantsIn(code)).toEqual({ label: UNKNOWN })
  })

  test('a name that is exported may be used by another that is', () => {
    const code = "export const label = 'ok'\nexport const loud = label.toUpperCase()"
    expect(constantsIn(code)).toEqual({ label: 'ok', loud: UNKNOWN })
  })

  test.each([
    ['a string without a letter', "export const dash = '— 1'"],
    ['a string without a letter that is a value', "export const dash = '' ?? 'OK'"],
    ['a number', 'export const count = 1'],
    ['a regular expression', 'export const word = /OK/u'],
    ['a sum of numbers', 'export const count = 60 * 60 + 1'],
    ['a sum without a letter', "export const count = 1 + '%'"],
    ['a condition', "export const isShort = globalThis.kind === 'short'"],
    ['a condition of the build', 'export const isDevelopment = import.meta.env.DEV'],
    ['a condition on its mode', "export const isStaging = import.meta.env.MODE === 'staging'"],
    ['two conditions', "export const isOpen = import.meta.env.DEV && import.meta.env.MODE === 'x'"],
    ['what is not so', 'export const isWide = !globalThis.isNarrow'],
    ['a kind', 'export const kind = typeof globalThis.label'],
    ['the length of a string', "export const count = 'OK'.length"],
    ['a method of what is no string', 'export const count = (1).toFixed(2)'],
    ['a call', "export const label = String('OK')"],
    ['a function', "export function start() { return 'OK' }"],
    ['a function listed', "function start() { return 'OK' }\nexport { start }"],
    ['a function value', "export const start = () => 'OK'"],
    ['a function expression', "export const start = function () { return 'OK' }"],
    ['a default function', "export default function () { return 'OK' }"],
    ['a default function with a name', "export default function start() { return 'OK' }"],
    ['a class', "export class Panel { title = 'OK' }"],
    ['a default class', "export default class { title = 'OK' }"],
    ['a class value', "export const Panel = class { title = 'OK' }"],
    ['an object', "export const labels = { save: 'OK' }"],
    ['a member of an object', "const labels = { save: 'OK' }\nexport const label = labels.save"],
    ['an instance', "export const label = new String('OK')"],
    ['an array', "export const labels = ['OK']"],
    ['a constant kept to itself', "const label = 'OK'\nconsole.log(label)"],
    ['a part of what it takes apart', "export const { label = 'OK' } = globalThis"],
    ['an import', "import label from './OK'\nexport { label }"],
    ['a part of an import', "import * as all from './OK'\nexport const label = all.label"],
    ["another module's export", "const label = 'OK'\nexport { label } from './own'"],
    ["all of another module's exports", "export * from './OK'"],
    ['a name of itself', 'export const label = () => label\nexport { label as same }'],
    ['nothing', '']
  ])('%s is none a bundler moves', (_kind, code) => {
    expect(constantsIn(code)).toEqual({})
  })

  test('names that are each given the other end', () => {
    expect(constantsIn('var a = b\nvar b = a\nexport { a, b }')).toEqual({ a: UNKNOWN, b: UNKNOWN })
  })
})
