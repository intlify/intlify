import { resolve } from 'node:path'

import { describe, expect, test, vi } from 'vite-plus/test'

import intlify, { isKept, unitPath } from '../src/vite.ts'

import type { NativeBinding } from '../src/native.ts'

const root = resolve('/project')
const config = resolve(root, 'intlify.config.json')

function plugin() {
  const native = {
    transformUnit: vi.fn<NativeBinding['transformUnit']>((_config, _profile, path, code) =>
      path === 'src/app.ts' ? `lowered:${code}` : null
    ),
    localeModule: vi.fn<NativeBinding['localeModule']>(
      (_config, _profile, locale) => `module:${locale}`
    ),
    catalogModule: vi.fn<NativeBinding['catalogModule']>(() => 'catalog')
  }
  const instance = intlify({ profile: 'web-app' }, () => native)
  const hook = (name: string) => {
    const value = (instance as unknown as Record<string, unknown>)[name]
    return (typeof value === 'function' ? value : (value as { handler: unknown }).handler) as (
      ...args: unknown[]
    ) => unknown
  }
  const invalidated: unknown[] = []
  const sent: unknown[] = []
  const server = {
    moduleGraph: {
      idToModuleMap: new Map<string, unknown>([
        ['\0virtual:intlify/locales', 'catalog-module'],
        ['\0virtual:intlify/locale/ja', 'ja-module'],
        [resolve(root, 'src/app.ts'), 'app-module'],
        [resolve(root, 'index.html'), 'page-module'],
        [resolve(root, 'node_modules/intlify/dist/runtime.js'), 'runtime-module']
      ]),
      invalidateModule: (module: unknown) => invalidated.push(module)
    },
    ws: { send: (payload: unknown) => sent.push(payload) }
  }
  hook('configResolved')({ root })
  return { native, hook, server, invalidated, sent }
}

describe('intlify/vite', () => {
  test('serves the generated modules under their virtual ids', () => {
    const { native, hook } = plugin()
    expect(hook('resolveId')('virtual:intlify/locales')).toBe('\0virtual:intlify/locales')
    expect(hook('resolveId')('virtual:intlify/locale/ja')).toBe('\0virtual:intlify/locale/ja')
    expect(hook('resolveId')('./app.ts')).toBeUndefined()
    expect(hook('load')('\0virtual:intlify/locales')).toBe('catalog')
    expect(hook('load')('\0virtual:intlify/locale/ja')).toBe('module:ja')
    expect(native.localeModule).toHaveBeenCalledWith(config, 'web-app', 'ja')
    expect(hook('load')(resolve(root, 'src/app.ts'))).toBeUndefined()
  })

  test('lowers source units only', () => {
    const { native, hook } = plugin()
    expect(hook('transform')('code', resolve(root, 'src/app.ts'))).toEqual({
      code: 'lowered:code',
      map: null
    })
    expect(native.transformUnit).toHaveBeenCalledWith(config, 'web-app', 'src/app.ts', 'code')
    expect(hook('transform')('code', resolve(root, 'src/main.ts'))).toBeUndefined()
    expect(hook('transform')('code', resolve(root, 'node_modules/x/index.js'))).toBeUndefined()
    expect(native.transformUnit).toHaveBeenCalledTimes(2)
  })

  test('keeps the runtime out of dependency pre-bundling', () => {
    const { hook } = plugin()
    expect(hook('config')()).toEqual({ optimizeDeps: { exclude: ['intlify'] } })
  })

  test('a changed unit, kept file or configuration regenerates the modules and reloads', () => {
    const { hook, server, invalidated, sent } = plugin()
    expect(hook('handleHotUpdate')({ file: resolve(root, 'src/app.ts'), server })).toEqual([])
    // A unit is lowered again too: its handles number the messages of the
    // whole project, so a message added elsewhere can move them.
    expect(invalidated).toEqual(['catalog-module', 'ja-module', 'app-module'])
    expect(sent).toEqual([{ type: 'full-reload' }])
    for (const file of [resolve(root, '.intlify/registry/current.json'), config]) {
      invalidated.length = 0
      expect(hook('handleHotUpdate')({ file, server })).toEqual([])
      expect(invalidated).toEqual(['catalog-module', 'ja-module', 'app-module'])
    }
    expect(sent).toHaveLength(3)
    // Anything else is not this plugin's.
    expect(hook('handleHotUpdate')({ file: resolve(root, 'index.html'), server })).toBeUndefined()
    expect(sent).toHaveLength(3)
  })
})

describe('unitPath and isKept', () => {
  test('a unit is a script under src, and kept files are under .intlify', () => {
    expect(unitPath(config, resolve(root, 'src/app.ts'))).toBe('src/app.ts')
    expect(unitPath(config, `${resolve(root, 'src/lib/a.mjs')}?v=1`)).toBe('src/lib/a.mjs')
    expect(unitPath(config, resolve(root, 'src/types.d.ts'))).toBeUndefined()
    expect(unitPath(config, resolve(root, 'src/style.css'))).toBeUndefined()
    expect(unitPath(config, resolve(root, 'vite.config.ts'))).toBeUndefined()
    expect(unitPath(config, resolve('/elsewhere/src/app.ts'))).toBeUndefined()
    expect(isKept(config, resolve(root, '.intlify/registry/current.json'))).toBe(true)
    expect(isKept(config, resolve(root, 'src/app.ts'))).toBe(false)
  })
})
