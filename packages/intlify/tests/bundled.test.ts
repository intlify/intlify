import { parseAst } from 'vite'
import { describe, expect, test, vi } from 'vite-plus/test'

import { exportedTexts, heldIn } from '../src/bundled.ts'

import type { Chunk, ModuleReader } from '../src/bundled.ts'

const ID = '/project/lib/banner.ts'

/**
 * A build tool that read one module.
 *
 * @param code - The module's code, as every plugin left it.
 * @returns The build tool.
 */
function reading(code: string | null | undefined): ModuleReader {
  return {
    getModuleInfo: id => (id === ID && code !== undefined ? { code } : null),
    parse: parseAst
  }
}

/**
 * A chunk of a bundle.
 *
 * @param code - Its code.
 * @param renderedLength - How much code of the module it holds, when it names the module.
 * @returns The chunk.
 */
function chunkOf(code: string, renderedLength?: number): Chunk {
  return { code, modules: renderedLength === undefined ? {} : { [ID]: { renderedLength } } }
}

describe('heldIn', () => {
  test('a bundle holds a module a chunk has code of', () => {
    const reader = reading('export const count = 1')
    expect(heldIn(reader, [chunkOf(''), chunkOf('const count = 1', 15)])(ID)).toBe(true)
  })

  test('a bundle holds nothing of a module no chunk has code of', () => {
    const reader = reading("export function start() { console.log('Dev text') }")
    expect(heldIn(reader, [chunkOf("log('Dev text')")])(ID)).toBe(false)
    expect(heldIn(reader, [chunkOf("log('Dev text')", 0)])(ID)).toBe(false)
    expect(heldIn(reader, [])(ID)).toBe(false)
  })

  test('a bundle holds a constant written where another module uses it', () => {
    const reader = reading("export const label = 'Save'")
    const chunks = [chunkOf('start()'), chunkOf('e.title="Save the draft"')]
    expect(heldIn(reader, chunks)(ID)).toBe(true)
  })

  test('a bundle holds a module of several constants when it holds one of them', () => {
    const reader = reading("export const label = 'Dev panel'\nexport const save = 'Save'")
    expect(heldIn(reader, [chunkOf('e.title="Save"')])(ID)).toBe(true)
  })

  test('a bundle holds nothing of a constant that only what it leaves out uses', () => {
    const reader = reading("export const label = 'Dev panel'")
    expect(heldIn(reader, [chunkOf('start()'), chunkOf('panel("Dev")')])(ID)).toBe(false)
  })

  test.each([
    ['a quotation mark', "It's 1", "'It\\'s 1'"],
    ['a line break', 'One\ntwo', '"One\\ntwo"'],
    ['a line break of a template', 'One\ntwo', '`One\ntwo`'],
    ['a line break of a file that ends its lines with two', 'One\ntwo', '`One\r\ntwo`'],
    ['a line its code goes on in', 'One two', '"One \\\ntwo"'],
    ['a tab', 'One\ttwo', '"One\\ttwo"'],
    ['a carriage return', 'One\rtwo', '"One\\rtwo"'],
    ['a backslash', 'C:\\One', '"C:\\\\One"'],
    ['four digits', '保存', '"\\u4fdd\\u5B58"'],
    ['two digits', '10\u{a0}kg', '"10\\xA0kg"'],
    ['digits in braces', 'Go 🚀', '"Go \\u{1F680}"'],
    ['the last character there is', 'a\u{10ffff}', '"a\\u{0010FFFF}"'],
    ['two halves', 'Go 🚀', '"Go \\ud83d\\ude80"']
  ])('a string is known however the bundle writes %s', (_kind, text, written) => {
    const reader = reading(`export const label = ${JSON.stringify(text)}`)
    expect(heldIn(reader, [chunkOf(`e.title=${written}`)])(ID)).toBe(true)
  })

  test('an escape of no character is none', () => {
    const reader = reading("export const label = 'Save'")
    const chunks = [chunkOf('css`\\u{110000} \\uSave`')]
    expect(heldIn(reader, chunks)(ID)).toBe(true)
  })

  test('a string a method makes of another is taken to be held', () => {
    const reader = reading("export const label = 'save'.toUpperCase()")
    expect(heldIn(reader, [chunkOf('start()')])(ID)).toBe(true)
  })

  test('a bundle tells of each module it is asked of', () => {
    const codes: Record<string, string> = {
      'a.ts': "export const label = 'Save'",
      'b.ts': "export const label = 'Undo'",
      'c.ts': "export const label = 'Close'"
    }
    const reader = { getModuleInfo: (id: string) => ({ code: codes[id] }), parse: parseAst }
    const isHeld = heldIn(reader, [chunkOf('"Close"'), chunkOf('"Save"')])
    expect(Object.keys(codes).filter(isHeld)).toEqual(['a.ts', 'c.ts'])
  })

  test('a module whose code is not known is taken to be held', () => {
    expect(heldIn(reading(undefined), [])(ID)).toBe(true)
    expect(heldIn(reading(null), [])(ID)).toBe(true)
  })

  test('a module that cannot be parsed is taken to be held', () => {
    const reader = reading('export const label = <b />')
    const parse = vi.spyOn(reader, 'parse')
    expect(heldIn(reader, [])(ID)).toBe(true)
    expect(parse).toHaveBeenCalledOnce()
  })
})

describe('exportedTexts', () => {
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
    ['a template that holds a string', "export const label = `To ${'OK'}!`", ['To ', 'OK']],
    ['a sum', "export const label = 'It is' + 1 + ' OK'", ['It is', ' OK']],
    ['a condition', "export const label = globalThis.short ? '1' : 'OK'", ['OK']],
    ['a default for nothing', "export const label = null ?? 'OK'", ['OK']],
    ['an argument', "export const label = String('OK')", ['OK']],
    ['text in another script', "export const label = '保存'", ['保存']],
    ['two constants', "export const a = 'A'\nexport const b = 'B'", ['A', 'B']]
  ])('%s with a letter is text', (_kind, code, texts) => {
    expect(new Set(exportedTexts(parseAst(code)))).toEqual(new Set(texts))
  })

  test.each([
    ['a method of a string', "export const label = 'ok'.toUpperCase()"],
    ['a method of a sum', "export const label = ('O' + 'K').trim()"],
    ['a method of a name', "const label = 'ok'\nexport const loud = label.toUpperCase()"],
    ['a character of a string', "export const label = 'OK'[0]"]
  ])('%s may be any text', (_kind, code) => {
    expect(exportedTexts(parseAst(code))).toEqual([undefined])
  })

  test.each([
    ['a string without a letter', "export const dash = '— 1'"],
    ['a template without a letter', 'export const count = `${1}`'],
    ['a number', 'export const count = 1'],
    ['a regular expression', 'export const word = /OK/u'],
    ['a method of what is no string', 'export const count = (1).toFixed(2)'],
    ['a member by its name', "export const base = import.meta.env['BASE']"],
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
    expect(exportedTexts(parseAst(code))).toEqual([])
  })

  test('names that are each given the other end', () => {
    expect(exportedTexts(parseAst('var a = b\nvar b = a\nexport { a, b }'))).toEqual([])
  })
})
