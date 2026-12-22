import { parseAst } from 'vite'
import { describe, expect, test, vi } from 'vite-plus/test'

import { exportsText, isHeld } from '../src/bundled.ts'

import type { ModuleReader } from '../src/bundled.ts'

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

describe('isHeld', () => {
  test('a bundle holds a module a chunk has code of', () => {
    const reader = reading('export const count = 1')
    const chunks = [{ modules: {} }, { modules: { [ID]: { renderedLength: 12 } } }]
    expect(isHeld(reader, chunks, ID)).toBe(true)
  })

  test('a bundle holds nothing of a module no chunk has code of', () => {
    const reader = reading("export function start() { console.log('Dev text') }")
    expect(isHeld(reader, [{ modules: {} }], ID)).toBe(false)
    expect(isHeld(reader, [{ modules: { [ID]: { renderedLength: 0 } } }], ID)).toBe(false)
    expect(isHeld(reader, [], ID)).toBe(false)
  })

  test('a bundle may hold text a module exports though no chunk names the module', () => {
    expect(isHeld(reading("export const label = 'OK'"), [{ modules: {} }], ID)).toBe(true)
  })

  test('a module whose code is not known is taken to be held', () => {
    expect(isHeld(reading(undefined), [], ID)).toBe(true)
    expect(isHeld(reading(null), [], ID)).toBe(true)
  })

  test('a module that cannot be parsed is taken to be held', () => {
    const reader = reading('export const label = <b />')
    const parse = vi.spyOn(reader, 'parse')
    expect(isHeld(reader, [], ID)).toBe(true)
    expect(parse).toHaveBeenCalledOnce()
  })
})

describe('exportsText', () => {
  test.each([
    ['a constant', "export const label = 'OK'"],
    ['a variable', "export let label = 'OK'"],
    ['one of several', "export const count = 1, label = 'OK'"],
    ['a default value', "export default 'OK'"],
    ['a name listed', "const label = 'OK'\nexport { label }"],
    ['a name listed under another', "const label = 'OK'\nexport { label as default }"],
    ['a name declared after its export', "export { label }\nconst label = 'OK'"],
    ['a default name', "const label = 'OK'\nexport default label"],
    ['a name of a name', "const label = 'OK'\nconst same = label\nexport { same }"],
    ['a template', 'export const label = `OK`'],
    ['a template that holds a string', "export const label = `${'OK'}!`"],
    ['a sum', "export const label = 1 + ' OK'"],
    ['a condition', "export const label = globalThis.short ? '1' : 'OK'"],
    ['a default for nothing', "export const label = null ?? 'OK'"],
    ['a method of a string', "export const label = 'ok'.toUpperCase()"],
    ['an argument', "export const label = String('OK')"],
    ['text in another script', "export const label = '保存'"]
  ])('%s with a letter is text', (_kind, code) => {
    expect(exportsText(parseAst(code))).toBe(true)
  })

  test.each([
    ['a string without a letter', "export const dash = '— 1'"],
    ['a template without a letter', 'export const count = `${1}`'],
    ['a number', 'export const count = 1'],
    ['a regular expression', 'export const word = /OK/u'],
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
    expect(exportsText(parseAst(code))).toBe(false)
  })

  test('names that are each given the other end', () => {
    expect(exportsText(parseAst('var a = b\nvar b = a\nexport { a, b }'))).toBe(false)
  })
})
