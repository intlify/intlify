import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'

import { afterEach, beforeEach, describe, expect, test, vi } from 'vite-plus/test'

import intlify, { isKept, unitPath } from '../src/vite.ts'

import type { FailurePlace, NativeBinding } from '../src/native.ts'

const root = resolve('/project')
const config = resolve(root, 'intlify.config.json')

function plugin(
  options: { devUpdates?: boolean } = {},
  command: 'build' | 'serve' = 'build',
  at = root
) {
  const native = {
    transformUnit: vi.fn<NativeBinding['transformUnit']>((_config, _profile, path, code) =>
      path === 'src/app.ts' ? `lowered:${code}` : null
    ),
    localeModule: vi.fn<NativeBinding['localeModule']>(
      (_config, _profile, locale) => `module:${locale}`
    ),
    catalogModule: vi.fn<NativeBinding['catalogModule']>(() => 'catalog'),
    untranslated: vi.fn<NativeBinding['untranslated']>(() => ['a in ja']),
    devUpdate: vi.fn<NativeBinding['devUpdate']>(() => '1 continued, 0 allocated, 0 retired')
  }
  const instance = intlify({ profile: 'web-app', ...options }, () => native)
  const hook = (name: string) => {
    const value = (instance as unknown as Record<string, unknown>)[name]
    return (typeof value === 'function' ? value : (value as { handler: unknown }).handler) as (
      ...args: unknown[]
    ) => unknown
  }
  const invalidated: unknown[] = []
  const logged: string[] = []
  const sent: unknown[] = []
  const server = {
    config: {
      logger: {
        info: (message: string) => logged.push(`info ${message}`),
        warn: (message: string) => logged.push(`warn ${message}`)
      }
    },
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
  hook('configResolved')({ root: at, command })
  hook('configureServer')(server)
  // The dev server tells each of its environments, the page's first.
  const update = (
    file: string,
    type: 'create' | 'update' | 'delete' = 'update',
    environment = 'client'
  ) => hook('hotUpdate').call({ environment: { name: environment } }, { type, file, server })
  return { native, hook, update, server, invalidated, logged, sent }
}

/**
 * A failure the binding throws, with the place of the declaration it names.
 *
 * @param place - The place, when the failure names a declaration.
 * @returns The error.
 */
function failure(place?: FailurePlace): Error {
  const error = new Error('the identity registry does not cover 1 declaration(s)')
  return place === undefined ? error : Object.assign(error, { place })
}

/**
 * What `run` throws.
 *
 * @param run - What to run.
 * @returns The thrown value, with the properties a build tool reads.
 */
function thrown(run: () => unknown): Error & { id?: string; loc?: unknown } {
  try {
    run()
  } catch (error) {
    return error as Error
  }
  throw new Error('nothing was thrown')
}

const declared = { path: 'src/app.ts', line: 23, column: 22 }
const app = resolve(root, 'src/app.ts')
/** The projects the tests wrote, removed after each test. */
const written: string[] = []

/**
 * Write a project whose only unit is `src/app.ts`.
 *
 * @param text - The unit's text.
 * @returns The project's root.
 */
function projectWith(text: string): string {
  const dir = mkdtempSync(join(tmpdir(), 'intlify-vite-'))
  written.push(dir)
  mkdirSync(join(dir, 'src'))
  writeFileSync(join(dir, 'src/app.ts'), text)
  return dir
}

describe('intlify/vite', () => {
  beforeEach(() => {
    vi.useFakeTimers()
  })
  afterEach(() => {
    vi.useRealTimers()
    for (const dir of written.splice(0)) {
      rmSync(dir, { recursive: true, force: true })
    }
  })

  test('serves the generated modules under their virtual ids', () => {
    const { native, hook } = plugin()
    expect(hook('resolveId')('virtual:intlify/locales')).toBe('\0virtual:intlify/locales')
    expect(hook('resolveId')('virtual:intlify/locale/ja')).toBe('\0virtual:intlify/locale/ja')
    expect(hook('resolveId')('./app.ts')).toBeUndefined()
    expect(hook('load')('\0virtual:intlify/locales')).toBe('catalog')
    expect(hook('load')('\0virtual:intlify/locale/ja')).toBe('module:ja')
    expect(native.localeModule).toHaveBeenCalledWith(config, 'web-app', 'ja', false)
    expect(hook('load')(resolve(root, 'src/app.ts'))).toBeUndefined()
  })

  test('lowers source units only', () => {
    const { native, hook } = plugin()
    expect(hook('transform')('code', resolve(root, 'src/app.ts'))).toEqual({
      code: 'lowered:code',
      map: null
    })
    expect(native.transformUnit).toHaveBeenCalledWith(
      config,
      'web-app',
      'src/app.ts',
      'code',
      false
    )
    expect(hook('transform')('code', resolve(root, 'src/main.ts'))).toBeUndefined()
    expect(hook('transform')('code', resolve(root, 'node_modules/x/index.js'))).toBeUndefined()
    expect(native.transformUnit).toHaveBeenCalledTimes(2)
  })

  test('keeps the runtime out of dependency pre-bundling', () => {
    const { hook } = plugin()
    expect(hook('config')()).toEqual({ optimizeDeps: { exclude: ['intlify'] } })
  })

  test('a changed unit, kept file or configuration regenerates the modules and reloads', () => {
    const { update, invalidated, sent } = plugin()
    expect(update(resolve(root, 'src/app.ts'))).toEqual([])
    // A unit is lowered again too: its handles number the messages of the
    // whole project, so a message added elsewhere can move them.
    expect(invalidated).toEqual(['catalog-module', 'ja-module', 'app-module'])
    vi.advanceTimersByTime(100)
    expect(sent).toEqual([{ type: 'full-reload' }])
    for (const file of [resolve(root, '.intlify/registry/current.json'), config]) {
      invalidated.length = 0
      expect(update(file)).toEqual([])
      expect(invalidated).toEqual(['catalog-module', 'ja-module', 'app-module'])
      vi.advanceTimersByTime(100)
    }
    expect(sent).toHaveLength(3)
    // Anything else is not this plugin's.
    expect(update(resolve(root, 'index.html'))).toBeUndefined()
    vi.advanceTimersByTime(100)
    expect(sent).toHaveLength(3)
  })

  test('a burst of changes reloads the page once', () => {
    const { update, sent } = plugin()
    update(resolve(root, 'src/app.ts'))
    for (const name of ['current.json', 'artifacts/registry.json', 'artifacts/inventory.json']) {
      vi.advanceTimersByTime(60)
      update(resolve(root, '.intlify/registry', name))
    }
    vi.advanceTimersByTime(99)
    expect(sent).toEqual([])
    vi.advanceTimersByTime(1)
    expect(sent).toEqual([{ type: 'full-reload' }])
  })

  test('the dev server builds the locale modules for development', () => {
    const { native, hook } = plugin({}, 'serve')
    hook('load')('\0virtual:intlify/locale/ja')
    expect(native.localeModule).toHaveBeenCalledWith(config, 'web-app', 'ja', true)
  })

  test('the dev server reports the messages shown as source once for the same list', () => {
    const { hook, logged } = plugin({}, 'serve')
    hook('load')('\0virtual:intlify/locale/ja')
    hook('load')('\0virtual:intlify/locale/ja')
    expect(logged).toEqual([
      'warn [intlify] 1 message(s) show their source text until translated (run `intlify sync`):\n  a in ja'
    ])
  })

  test('the dev server reports a changed list again, one message per line', () => {
    const { native, hook, logged } = plugin({}, 'serve')
    hook('load')('\0virtual:intlify/locale/ja')
    native.untranslated.mockImplementation(() => ['a in ja', 'b in ja'])
    hook('load')('\0virtual:intlify/locale/ja')
    expect(logged).toEqual([
      'warn [intlify] 1 message(s) show their source text until translated (run `intlify sync`):\n  a in ja',
      'warn [intlify] 2 message(s) show their source text until translated (run `intlify sync`):\n  a in ja\n  b in ja'
    ])
  })

  test('a changed unit reloads the page without an update when devUpdates is off', () => {
    const { native, update, invalidated, sent } = plugin({}, 'serve')
    expect(update(resolve(root, 'src/app.ts'))).toEqual([])
    expect(native.devUpdate).not.toHaveBeenCalled()
    expect(invalidated).toEqual(['catalog-module', 'ja-module', 'app-module'])
    vi.advanceTimersByTime(100)
    expect(sent).toEqual([{ type: 'full-reload' }])
  })

  test('a changed unit updates the registry when devUpdates is on, then reloads the page', () => {
    const { native, update, logged, sent } = plugin({ devUpdates: true }, 'serve')
    expect(update(resolve(root, 'src/app.ts'))).toEqual([])
    expect(native.devUpdate).toHaveBeenCalledWith(config, 'web-app')
    expect(logged).toEqual([
      'info [intlify] identity registry updated: 1 continued, 0 allocated, 0 retired'
    ])
    vi.advanceTimersByTime(100)
    expect(sent).toEqual([{ type: 'full-reload' }])
  })

  test('a created unit updates the registry when devUpdates is on, then reloads the page', () => {
    const { native, update, sent } = plugin({ devUpdates: true }, 'serve')
    expect(update(resolve(root, 'src/new.ts'), 'create')).toEqual([])
    expect(native.devUpdate).toHaveBeenCalledWith(config, 'web-app')
    vi.advanceTimersByTime(100)
    expect(sent).toEqual([{ type: 'full-reload' }])
  })

  test('a deleted unit updates the registry when devUpdates is on, then reloads the page', () => {
    const { native, update, sent } = plugin({ devUpdates: true }, 'serve')
    expect(update(resolve(root, 'src/app.ts'), 'delete')).toEqual([])
    expect(native.devUpdate).toHaveBeenCalledWith(config, 'web-app')
    vi.advanceTimersByTime(100)
    expect(sent).toEqual([{ type: 'full-reload' }])
  })

  test('a created kept file regenerates the modules and reloads the page', () => {
    const { update, invalidated, sent } = plugin({}, 'serve')
    expect(update(resolve(root, '.intlify/store/fr.json'), 'create')).toEqual([])
    expect(invalidated).toEqual(['catalog-module', 'ja-module', 'app-module'])
    vi.advanceTimersByTime(100)
    expect(sent).toEqual([{ type: 'full-reload' }])
  })

  test('another environment of the dev server is left alone', () => {
    const { native, update, invalidated, sent } = plugin({ devUpdates: true }, 'serve')
    expect(update(resolve(root, 'src/app.ts'), 'update', 'ssr')).toBeUndefined()
    expect(native.devUpdate).not.toHaveBeenCalled()
    expect(invalidated).toEqual([])
    vi.advanceTimersByTime(100)
    expect(sent).toEqual([])
  })

  test('a changed kept file reloads the page without an update, even when devUpdates is on', () => {
    const { native, update, sent } = plugin({ devUpdates: true }, 'serve')
    expect(update(resolve(root, '.intlify/store/ja.json'))).toEqual([])
    expect(native.devUpdate).not.toHaveBeenCalled()
    vi.advanceTimersByTime(100)
    expect(sent).toEqual([{ type: 'full-reload' }])
  })

  test('another file is left alone, even when devUpdates is on', () => {
    const { native, update } = plugin({ devUpdates: true }, 'serve')
    expect(update(resolve(root, 'index.html'))).toBeUndefined()
    expect(native.devUpdate).not.toHaveBeenCalled()
  })

  test('an update that needs a decision is reported, not published', () => {
    const { native, update, logged, sent } = plugin({ devUpdates: true }, 'serve')
    native.devUpdate.mockImplementation(() => {
      throw new Error('1 identity association(s) are not established')
    })
    update(resolve(root, 'src/app.ts'))
    // The reason says what settles it; another update would refuse the same.
    expect(logged).toEqual([
      'warn [intlify] the identity registry was not updated:\n1 identity association(s) are not established'
    ])
    vi.advanceTimersByTime(100)
    expect(sent).toEqual([{ type: 'full-reload' }])
  })

  test('the dev server shows a unit that failed to build on the declaration the failure names', () => {
    const { native, hook } = plugin({}, 'serve')
    native.transformUnit.mockImplementation(() => {
      throw failure(declared)
    })
    const error = thrown(() => hook('transform')('code', resolve(root, 'src/main.ts')))
    expect(error.id).toBe(app)
    expect(error.loc).toEqual({ file: app, line: 23, column: 21 })
  })

  test('the dev server shows a locale module that failed to build on the declaration', () => {
    const { native, hook } = plugin({}, 'serve')
    native.localeModule.mockImplementation(() => {
      throw failure(declared)
    })
    const error = thrown(() => hook('load')('\0virtual:intlify/locale/ja'))
    expect(error.id).toBe(app)
    expect(error.loc).toEqual({ file: app, line: 23, column: 21 })
  })

  test('the dev server shows a catalog module that failed to build on the declaration', () => {
    const { native, hook } = plugin({}, 'serve')
    native.catalogModule.mockImplementation(() => {
      throw failure(declared)
    })
    const error = thrown(() => hook('load')('\0virtual:intlify/locales'))
    expect(error.id).toBe(app)
    expect(error.loc).toEqual({ file: app, line: 23, column: 21 })
  })

  test('the dev server gives Vite the column in UTF-16 code units', () => {
    // The place counts characters, and the emoji before the literal is two
    // code units.
    const project = projectWith(
      "import { intent } from 'intlify'\nconst marker = '😀'; save.textContent = 'Save now'\n"
    )
    const { native, hook } = plugin({}, 'serve', project)
    native.transformUnit.mockImplementation(() => {
      throw failure({ path: 'src/app.ts', line: 2, column: 40 })
    })
    const error = thrown(() => hook('transform')('code', join(project, 'src/main.ts')))
    expect(error.loc).toEqual({ file: join(project, 'src/app.ts'), line: 2, column: 40 })
  })

  test('the dev server still shows a failure whose line the file no longer has', () => {
    // The file changed after the build read it.
    const project = projectWith('export {}\n')
    const { native, hook } = plugin({}, 'serve', project)
    const placed = failure(declared)
    native.transformUnit.mockImplementation(() => {
      throw placed
    })
    const error = thrown(() => hook('transform')('code', join(project, 'src/main.ts')))
    expect(error).toBe(placed)
    expect(error.id).toBe(join(project, 'src/app.ts'))
  })

  test('the dev server leaves a failure that names no declaration as it is', () => {
    const { native, hook } = plugin({}, 'serve')
    const unplaced = failure()
    native.transformUnit.mockImplementation(() => {
      throw unplaced
    })
    const error = thrown(() => hook('transform')('code', resolve(root, 'src/main.ts')))
    expect(error).toBe(unplaced)
    expect(error.id).toBeUndefined()
    expect(error.loc).toBeUndefined()
  })

  test('the dev server leaves a thrown value other than an error as it is', () => {
    const { native, hook } = plugin({}, 'serve')
    // Only an error of the binding is placed, whatever a value carries.
    const value = { place: declared }
    native.transformUnit.mockImplementation(() => {
      throw value
    })
    const error = thrown(() => hook('transform')('code', resolve(root, 'src/main.ts')))
    expect(error).toBe(value)
    expect(error.id).toBeUndefined()
    expect(error.loc).toBeUndefined()
  })

  test('a build leaves a failure as it is', () => {
    const { native, hook } = plugin()
    native.transformUnit.mockImplementation(() => {
      throw failure(declared)
    })
    const error = thrown(() => hook('transform')('code', resolve(root, 'src/main.ts')))
    expect(error.id).toBeUndefined()
    expect(error.loc).toBeUndefined()
  })
})

describe('unitPath', () => {
  test('a script under src is a unit, named by its path from the project root', () => {
    expect(unitPath(config, resolve(root, 'src/app.ts'))).toBe('src/app.ts')
  })

  test('the query of a module id is not part of the path', () => {
    expect(unitPath(config, `${resolve(root, 'src/lib/a.mjs')}?v=1`)).toBe('src/lib/a.mjs')
  })

  test('declaration files and files other than scripts are not units', () => {
    expect(unitPath(config, resolve(root, 'src/types.d.ts'))).toBeUndefined()
    expect(unitPath(config, resolve(root, 'src/style.css'))).toBeUndefined()
  })

  test('a script outside src is not a unit', () => {
    expect(unitPath(config, resolve(root, 'vite.config.ts'))).toBeUndefined()
    expect(unitPath(config, resolve('/elsewhere/src/app.ts'))).toBeUndefined()
  })
})

describe('isKept', () => {
  test('a file under .intlify is kept', () => {
    expect(isKept(config, resolve(root, '.intlify/registry/current.json'))).toBe(true)
  })

  test('a file elsewhere is not kept', () => {
    expect(isKept(config, resolve(root, 'src/app.ts'))).toBe(false)
  })
})
