import { resolve } from 'node:path'

import { describe, expect, test, vi } from 'vite-plus/test'

import intlify, { unitPath } from '../src/vite.ts'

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
  hook('configResolved')({ root })
  return { native, hook }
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
})

describe('unitPath', () => {
  test('is the path below the project root of a script under src', () => {
    expect(unitPath(config, resolve(root, 'src/app.ts'))).toBe('src/app.ts')
    expect(unitPath(config, `${resolve(root, 'src/lib/a.mjs')}?v=1`)).toBe('src/lib/a.mjs')
    expect(unitPath(config, resolve(root, 'src/types.d.ts'))).toBeUndefined()
    expect(unitPath(config, resolve(root, 'src/style.css'))).toBeUndefined()
    expect(unitPath(config, resolve(root, 'vite.config.ts'))).toBeUndefined()
    expect(unitPath(config, resolve('/elsewhere/src/app.ts'))).toBeUndefined()
  })
})
