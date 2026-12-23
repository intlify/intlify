import { parseAst } from 'vite'
import { describe, expect, test, vi } from 'vite-plus/test'

import { exportsOf, heldIn } from '../src/bundled.ts'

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
    getModuleInfo: (id: string) =>
      id in modules ? { code: modules[id]?.code, importers: modules[id]?.importers ?? [] } : null,
    parse: parseAst
  }
  return [reader, [{ modules: {} }, { modules: Object.fromEntries(rendered) }]]
}

/**
 * Whether the bundle of a build holds what `label.ts` says.
 *
 * @param modules - The modules the build read, by their IDs.
 * @returns Whether it does.
 */
function isLabelHeld(modules: Readonly<Record<string, Built>>): boolean {
  return heldIn(...buildOf(modules))('label.ts')
}

const LABEL = { code: "export const label = 'OK'", importers: ['main.ts'] }
const MAIN = "import { label } from './label.ts'\ntitle(label)"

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

  test('a bundle holds nothing of a constant that only what it leaves out uses', () => {
    const main = { code: `${MAIN}\nstart()`, rendered: 'start()' }
    expect(isLabelHeld({ 'label.ts': LABEL, 'main.ts': main })).toBe(false)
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
    ['a string', "title('OK')"],
    ['a template', 'title(`OK`)']
  ])('the same text the module that imports it writes as %s is not its', (_kind, own) => {
    const main = { code: `import { label } from './label.ts'\n${own}`, rendered: 'title("OK")' }
    expect(isLabelHeld({ 'label.ts': LABEL, 'main.ts': main })).toBe(false)
  })

  test('a text the module that imports it writes twice is not its', () => {
    const own = "title('OK')\ntitle('OK')"
    const main = { code: `import { label } from './label.ts'\n${own}`, rendered: own }
    expect(isLabelHeld({ 'label.ts': LABEL, 'main.ts': main })).toBe(false)
  })

  test.each([
    ['another call', "start('OK')", 'start("OK")'],
    ['a method', "main.title('OK')", 'main.title("OK")'],
    ['what it sets', "main.text = 'OK'", 'main.text = "OK"'],
    ['what it declares', "const word = 'OK'", 'var word = "OK"'],
    ['a property', "start({ kind: 'OK' })", 'start({ kind: "OK" })'],
    ['a list', "start(['a', 'OK'])", 'start(["a", "OK"])'],
    ['a function', "start(() => 'OK')", 'start(() => "OK")'],
    ['a part of a template', 'start(`OK ${count}`)', 'start(`OK ${count}`)']
  ])('the same text the module that imports it writes in %s is not its', (_kind, own, rendered) => {
    const main = { code: `${MAIN}\n${own}`, rendered }
    const label = { ...LABEL, code: "export const label = 'OK'\nexport const more = 'OK '" }
    expect(isLabelHeld({ 'label.ts': label, 'main.ts': main })).toBe(false)
  })

  test.each([
    ['another call', "start('OK')"],
    ['another method', "main.start('OK')"],
    ['what it sets', "main.text = 'OK'"],
    ['what it declares', "const word = 'OK'"],
    ['a property', "title({ kind: 'OK' })"],
    ['a function', "const word = () => 'OK'"],
    ['an operand', "title(word === 'OK')"]
  ])('a constant is known where the bundle leaves out the same text of %s', (_kind, own) => {
    const main = { code: `${own}\n${MAIN}`, rendered: 'title("OK")' }
    expect(isLabelHeld({ 'label.ts': LABEL, 'main.ts': main })).toBe(true)
  })

  test.each([
    ['calls by another name', "show('OK')", 'title("OK")'],
    ['chooses', "start(isProduction ? 'OK' : '')", 'start("OK")'],
    ['sets', "word = 'OK'", 'let word = "OK"']
  ])('the same text stays its own where the bundle writes anew what %s', (_kind, own, rendered) => {
    const code = `import { label } from './label.ts'\nif (isDevelopment) log(label)\n${own}`
    expect(isLabelHeld({ 'label.ts': LABEL, 'main.ts': { code, rendered } })).toBe(false)
  })

  test('a constant of a namespace is known where the bundle leaves out the same text', () => {
    const own = "import * as all from './label.ts'\nstart('OK')\ntitle(all.label)"
    const main = { code: own, rendered: 'title("OK")' }
    expect(isLabelHeld({ 'label.ts': LABEL, 'main.ts': main })).toBe(true)
  })

  test.each([
    ['sets by another name', "main.title = 'OK'", 'main.text = label', 'main.text = "OK"'],
    ['declares by another name', "const word = 'OK'", 'const same = label', 'const same = "OK"'],
    [
      'keeps by another name',
      "start({ kind: 'OK' })",
      'start({ word: label })',
      'start({ word: "OK" })'
    ],
    ['gives in another way', "const word = () => 'OK'", 'start([label])', 'start(["OK"])'],
    [
      'chooses the other way',
      "start(on ? 'OK' : '')",
      "start(on ? '' : label)",
      'start(on ? "" : "OK")'
    ],
    ['compares', "start(word === 'OK')", 'title(label === word)', 'title("OK" === word)']
  ])('a constant is known where the bundle leaves out what %s', (_kind, own, use, rendered) => {
    const code = `import { label } from './label.ts'\n${own}\n${use}`
    expect(isLabelHeld({ 'label.ts': LABEL, 'main.ts': { code, rendered } })).toBe(true)
  })

  test('the same text stays its own where the module names no import', () => {
    const own = "log(label)\nif (isDevelopment) title(word)\nshow('OK')"
    const main = { code: `import { label } from './label.ts'\n${own}`, rendered: 'title("OK")' }
    expect(isLabelHeld({ 'label.ts': LABEL, 'main.ts': main })).toBe(false)
  })

  test('a constant is known beside the same text of the module that imports it', () => {
    const main = { code: `${MAIN}\ntitle('OK')`, rendered: 'title("OK")\ntitle("OK")' }
    expect(isLabelHeld({ 'label.ts': LABEL, 'main.ts': main })).toBe(true)
  })

  test('a text two modules export is taken to be of each that is asked of', () => {
    const other = { code: "export const word = 'OK'", importers: ['main.ts'] }
    const own = "import { word } from './other.ts'\ntitle(word)\nstart(label)"
    const main = { code: `import { label } from './label.ts'\n${own}`, rendered: 'title("OK")' }
    expect(isLabelHeld({ 'label.ts': LABEL, 'other.ts': other, 'main.ts': main })).toBe(true)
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
    ['all of its exports', "export * from './label.ts'"],
    ['the name', "export { label } from './label.ts'"],
    ['the name it imports', "import { label } from './label.ts'\nexport { label }"],
    ['the default it imports', "import label from './label.ts'\nexport default label"],
    ['the namespace', "import * as all from './label.ts'\nexport { all }"],
    ['the name as another', "import { label } from './label.ts'\nexport const same = label"],
    ['a name for it', "import { label } from './label.ts'\nconst same = label\nexport { same }"],
    ['a name of a name', "import * as all from './label.ts'\nexport const same = all.label"],
    ['it or another', "import { label } from './label.ts'\nexport const same = ok ? label : ''"]
  ])('a constant is known by way of a module that exports %s, with code of its own', (_, code) => {
    const label = { ...LABEL, importers: ['index.ts'] }
    const index = { code: `${code}\nstart()`, importers: ['main.ts'], rendered: 'start()' }
    const main = { code: MAIN, rendered: 'title("OK")' }
    expect(isLabelHeld({ 'label.ts': label, 'index.ts': index, 'main.ts': main })).toBe(true)
  })

  test.each([
    ['nothing', "import { label } from './label.ts'\nstart(label)"],
    ['a value of its own', "import { label } from './label.ts'\nexport const count = 1"],
    ['a name of its own', "import { label } from './label.ts'\nconst own = 1\nexport { own }"],
    ['a function', "import { label } from './label.ts'\nexport const own = () => label"],
    ['what another gives', "import { label } from './label.ts'\nexport { own }\nconst same = label"]
  ])('no constant comes by way of a module that exports %s', (_kind, code) => {
    const label = { ...LABEL, importers: ['page.ts'] }
    const page = { code, importers: ['main.ts'], rendered: 'start()' }
    const main = { code: "import './page.ts'\ntitle(word)", rendered: 'title("OK")' }
    expect(isLabelHeld({ 'label.ts': label, 'page.ts': page, 'main.ts': main })).toBe(false)
  })

  test('a string that is made of another is any the module that imports it was given', () => {
    const label = { ...LABEL, code: "export const label = 'ok'.toUpperCase()" }
    const given = { code: MAIN, rendered: 'title("OK")' }
    expect(isLabelHeld({ 'label.ts': label, 'main.ts': given })).toBe(true)
    const none = { code: `${MAIN}\nstart('Go')`, rendered: 'start("Go")' }
    expect(isLabelHeld({ 'label.ts': label, 'main.ts': none })).toBe(false)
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
    const [reader, chunks] = buildOf({
      'a.ts': { code: "export const a = 'Save'", importers },
      'b.ts': { code: "export const b = 'Undo'", importers },
      'c.ts': { code: "export const c = 'Close'", importers },
      'main.ts': {
        code: "import { a } from './a.ts'\nimport { b } from './b.ts'\nimport { c } from './c.ts'",
        rendered: 'title("Close")\ntitle("Save")'
      }
    })
    const parse = vi.spyOn(reader, 'parse')
    expect(['a.ts', 'b.ts', 'c.ts'].filter(heldIn(reader, chunks))).toEqual(['a.ts', 'c.ts'])
    // Each of the three, and the code of the fourth before and in the bundle.
    expect(parse).toHaveBeenCalledTimes(5)
  })
})

describe('exportsOf', () => {
  test.each([
    ['a constant', "export const label = 'OK'", ['OK']],
    ['a variable', "export let label = 'OK'", ['OK']],
    ['one of several', "export const count = 1, label = 'OK'", ['OK']],
    ['a default value', "export default 'OK'", ['OK']],
    ['a name listed', "const label = 'OK'\nexport { label }", ['OK']],
    ['a name listed under another', "const label = 'OK'\nexport { label as default }", ['OK']],
    ['a name declared after its export', "export { label }\nconst label = 'OK'", ['OK']],
    ['a default name', "const label = 'OK'\nexport default label", ['OK']],
    ['a name of a name', "const label = 'OK'\nconst same = label\nexport { same }", ['OK']],
    ['a template', 'export const label = `OK`', ['OK']],
    ['a template of several lines', 'export const label = `One\\ntwo`', ['One\ntwo']],
    ['a condition', "export const label = globalThis.short ? '1' : 'OK'", ['OK']],
    ['a default for nothing', "export const label = null ?? 'OK'", ['OK']],
    ['text in another script', "export const label = '保存'", ['保存']],
    ['two constants', "export const a = 'A'\nexport const b = 'B'", ['A', 'B']]
  ])('%s with a letter is text', (_kind, code, texts) => {
    expect(exportsOf(parseAst(code)).texts).toEqual(new Set(texts))
  })

  test.each([
    ['a method of a string', "export const label = 'ok'.toUpperCase()"],
    ['a method of a sum', "export const label = ('O' + 'K').trim()"],
    ['a method of a name', "const label = 'ok'\nexport const loud = label.toUpperCase()"],
    ['a method of an exported name', 'export const n = 1\nexport const label = `${n}K`.trim()'],
    ['a character of a string', "export const label = 'OK'[0]"],
    ['a template that holds a string', "export const label = `To ${'OK'}!`"],
    ['a template that holds a number', 'export const label = `${1} OK`'],
    ['a sum', "export const label = 'It is' + 1 + ' OK'"],
    ['a sum of names', "const a = 'It is'\nconst b = 1\nexport const label = a + b"],
    ['an argument', "export const label = String('OK')"],
    ['a condition on a string', "export const label = globalThis.kind === 'a' ? 1 : 2"],
    ['what the build gives', 'export const name = import.meta.env.VITE_NAME']
  ])('%s may be any text', (_kind, code) => {
    expect(exportsOf(parseAst(code)).texts).toEqual(new Set([undefined]))
  })

  test('a name that is exported may be used by another that is', () => {
    const code = "export const label = 'ok'\nexport const loud = label.toUpperCase()"
    expect(exportsOf(parseAst(code)).texts).toEqual(new Set(['ok', undefined]))
  })

  test.each([
    ['a string without a letter', "export const dash = '— 1'"],
    ['a template without a letter', 'export const count = `${1}`'],
    ['a number', 'export const count = 1'],
    ['a regular expression', 'export const word = /OK/u'],
    ['a method of what is no string', 'export const count = (1).toFixed(2)'],
    ['a function', "export function start() { return 'OK' }"],
    ['a function value', "export const start = () => 'OK'"],
    ['a function expression', "export const start = function () { return 'OK' }"],
    ['a class', "export class Panel { title = 'OK' }"],
    ['a class value', "export const Panel = class { title = 'OK' }"],
    ['an object', "export const labels = { save: 'OK' }"],
    ['an array', "export const labels = ['OK']"],
    ['a constant kept to itself', "const label = 'OK'\nconsole.log(label)"],
    ['a constant without a value', 'export let label'],
    ['an import', "import label from './OK'\nexport { label }"],
    ["another module's export", "export { label } from './OK'"],
    ["all of another module's exports", "export * from './OK'"],
    ['a name of itself', 'export const label = () => label\nexport { label as same }'],
    ['nothing', '']
  ])('%s is none a bundler moves', (_kind, code) => {
    expect(exportsOf(parseAst(code)).texts).toEqual(new Set())
  })

  test('names that are each given the other end', () => {
    expect(exportsOf(parseAst('var a = b\nvar b = a\nexport { a, b }')).texts).toEqual(new Set())
  })
})
