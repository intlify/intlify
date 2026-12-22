import { mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'

import { afterEach, beforeEach, describe, expect, test, vi } from 'vite-plus/test'

import intlify, { isKept, unitPath } from '../src/vite.ts'
import {
  configPath,
  invalidateGenerated,
  isWatchedChange,
  projectPath,
  reportUntranslated,
  reportWarnings,
  scheduleReload
} from '../src/watch.ts'

import type { BuildBasis, FailurePlace, NativeBinding } from '../src/native.ts'
import type { DevServer, PendingReload } from '../src/watch.ts'

const root = resolve('/project')
const config = resolve(root, 'intlify.config.json')
/** What the binding says a production build read. */
const basis: BuildBasis = {
  configuration: 'sha256:c',
  registry: 'sha256:r',
  store: 'sha256:s',
  sources: 'sha256:u'
}

function plugin(
  options: { devUpdates?: boolean } = {},
  command: 'build' | 'serve' = 'build',
  at = root
) {
  const native = {
    buildBasis: vi.fn<NativeBinding['buildBasis']>(() => basis),
    releaseManifest: vi.fn<NativeBinding['releaseManifest']>(() => 'manifest'),
    transformUnit: vi.fn<NativeBinding['transformUnit']>((_config, _profile, path, code) =>
      path === 'src/app.ts' ? `lowered:${code}` : null
    ),
    localeModule: vi.fn<NativeBinding['localeModule']>(
      (_config, _profile, locale) => `module:${locale}`
    ),
    catalogModule: vi.fn<NativeBinding['catalogModule']>(() => ({
      code: 'catalog',
      warnings: [],
      warned: 0,
      fallbacks: []
    })),
    servicesModule: vi.fn<NativeBinding['servicesModule']>(() => 'services'),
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
  // Vite begins a build, and the dev server, with this hook.
  hook('buildStart')()
  // The dev server tells each of its environments, the page's first.
  const update = (
    file: string,
    type: 'create' | 'update' | 'delete' = 'update',
    environment = 'client'
  ) => hook('hotUpdate').call({ environment: { name: environment } }, { type, file, server })
  return { instance, native, hook, update, server, invalidated, logged, sent }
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

/** One kind of warning, as the binding gives it: its code with what it means, how to fix it, and two places. */
const MARKUP =
  "markup-not-assembled: It is text.\nfix: Assemble it.\n  src/app.ts:3:15  'Read {#b}this{/b}'\n  src/app.ts:9:15  'And {#b}that{/b}'"

/** The same kind in a log entry, each line indented under the first. */
const MARKUP_INDENTED =
  "markup-not-assembled: It is text.\n  fix: Assemble it.\n    src/app.ts:3:15  'Read {#b}this{/b}'\n    src/app.ts:9:15  'And {#b}that{/b}'"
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

afterEach(() => {
  vi.useRealTimers()
  for (const dir of written.splice(0)) {
    rmSync(dir, { recursive: true, force: true })
  }
})

/**
 * A dev server that records what it was told.
 *
 * @returns The server, and what it logged, invalidated and sent.
 */
function devServer() {
  const logged: string[] = []
  const invalidated: unknown[] = []
  const sent: unknown[] = []
  const server: DevServer = {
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
        [resolve(root, 'index.html'), 'page-module']
      ]),
      invalidateModule: (module: never) => invalidated.push(module)
    },
    ws: { send: (payload: unknown) => sent.push(payload) }
  }
  return { server, logged, invalidated, sent }
}

describe('config', () => {
  test('keeps the runtime out of dependency pre-bundling', () => {
    const { hook } = plugin()
    expect(hook('config')()).toEqual({ optimizeDeps: { exclude: ['intlify'] } })
  })
})

describe('resolveId', () => {
  test('the catalog resolves to its generated module', () => {
    const { hook } = plugin()
    expect(hook('resolveId')('virtual:intlify/locales')).toBe('\0virtual:intlify/locales')
  })

  test("a locale's module resolves to its generated module", () => {
    const { hook } = plugin()
    expect(hook('resolveId')('virtual:intlify/locale/ja')).toBe('\0virtual:intlify/locale/ja')
  })

  test('the services module resolves to its generated module', () => {
    const { hook } = plugin()
    expect(hook('resolveId')('virtual:intlify/services')).toBe('\0virtual:intlify/services')
  })

  test('another id is left to Vite', () => {
    const { hook } = plugin()
    expect(hook('resolveId')('./app.ts')).toBeUndefined()
  })

  /**
   * What the plugin's `resolveId` does with `id` imported by `importer`,
   * when Vite resolves it to `resolved`.
   *
   * @param id - The specifier.
   * @param importer - The importing module's file.
   * @param resolved - What Vite resolves the specifier to.
   * @param how - Whether Vite resolves it as external, and the options the hook is given.
   * @param how.external - Whether Vite resolves it as external.
   * @param how.options - The options the hook is given.
   * @returns What the hook returned, and the context it was called with.
   */
  function resolving(
    id: string,
    importer: string | undefined,
    resolved: string | null,
    { external = false, options = {} }: { external?: boolean; options?: object } = {}
  ) {
    const { hook } = plugin()
    const context = {
      resolve: vi.fn<
        (
          id: string,
          importer: string | undefined,
          options: object
        ) => Promise<{ id: string; external: boolean } | null>
      >(async () => (resolved === null ? null : { id: resolved, external })),
      error: (message: string) => {
        throw new Error(message)
      }
    }
    return { result: hook('resolveId').call(context, id, importer, options), context }
  }

  test("a unit's import that an alias resolves to a unit stops the build", async () => {
    const { result } = resolving(
      '@/inbox',
      resolve(root, 'src/pages/app.ts'),
      resolve(root, 'src/inbox.ts')
    )
    await expect(result).rejects.toThrow(
      'src/pages/app.ts imports the source unit src/inbox.ts through an alias or a path mapping, which Intlify does not follow; import it by a relative path, such as "../inbox.ts"'
    )
  })

  test('names the importing unit, not the path an alias makes, which is what Vite hands the hook', async () => {
    const { result } = resolving(
      resolve(root, 'src/inbox'),
      resolve(root, 'src/page.ts'),
      resolve(root, 'src/inbox.ts')
    )
    await expect(result).rejects.toMatchObject({
      message:
        'src/page.ts imports the source unit src/inbox.ts through an alias or a path mapping, which Intlify does not follow; import it by a relative path, such as "./inbox.ts"'
    })
  })

  test("suggests the relative path from the importer's own directory", async () => {
    const { result } = resolving(
      '@/lib/inbox',
      resolve(root, 'src/app.ts'),
      resolve(root, 'src/lib/inbox.ts')
    )
    await expect(result).rejects.toThrow('such as "./lib/inbox.ts"')
  })

  test('an import Vite resolves as external is left to Vite', async () => {
    const { result } = resolving(
      '@/inbox',
      resolve(root, 'src/app.ts'),
      resolve(root, 'src/inbox.ts'),
      {
        external: true
      }
    )
    await expect(result).resolves.toBeUndefined()
  })

  test("asks Vite to resolve the import with the hook's options, skipping this plugin", async () => {
    const importer = resolve(root, 'src/app.ts')
    const { result, context } = resolving(
      'lodash',
      importer,
      resolve(root, 'node_modules/lodash/index.js'),
      { options: { isEntry: false, attributes: {} } }
    )
    await result
    expect(context.resolve).toHaveBeenCalledWith('lodash', importer, {
      isEntry: false,
      attributes: {},
      skipSelf: true
    })
  })

  test("a unit's import of a package is left to Vite", async () => {
    const { result } = resolving(
      'lodash',
      resolve(root, 'src/app.ts'),
      resolve(root, 'node_modules/lodash/index.js')
    )
    await expect(result).resolves.toBeUndefined()
  })

  test('an import without an importer, an entry, is left to Vite', () => {
    const entry = resolving('@/inbox', undefined, resolve(root, 'src/inbox.ts'))
    expect(entry.result).toBeUndefined()
    expect(entry.context.resolve).not.toHaveBeenCalled()
  })

  test("a virtual module's id is left to Vite", () => {
    const virtual = resolving(
      '\0virtual:other',
      resolve(root, 'src/app.ts'),
      resolve(root, 'src/inbox.ts')
    )
    expect(virtual.result).toBeUndefined()
    expect(virtual.context.resolve).not.toHaveBeenCalled()
  })

  test('a relative import, and an import of a module that is no unit, are not resolved again', () => {
    const relative = resolving(
      './inbox',
      resolve(root, 'src/app.ts'),
      resolve(root, 'src/inbox.ts')
    )
    expect(relative.result).toBeUndefined()
    expect(relative.context.resolve).not.toHaveBeenCalled()
    const outside = resolving(
      '@/inbox',
      resolve(root, 'scripts/x.ts'),
      resolve(root, 'src/inbox.ts')
    )
    expect(outside.result).toBeUndefined()
    expect(outside.context.resolve).not.toHaveBeenCalled()
  })
})

describe('buildStart', () => {
  test('a build begins from what the binding says it read', () => {
    const { native } = plugin()
    expect(native.buildBasis).toHaveBeenCalledOnce()
    expect(native.buildBasis).toHaveBeenCalledWith(config, 'web-app')
  })

  test('the dev server begins from no basis', () => {
    const { native } = plugin({}, 'serve')
    expect(native.buildBasis).not.toHaveBeenCalled()
  })

  test('a build that cannot begin shows the failure by its message', () => {
    const { native, hook } = plugin()
    const thrownByBinding = failure(declared)
    native.buildBasis.mockImplementation(() => {
      throw thrownByBinding
    })
    const error = thrown(() => hook('buildStart')())
    expect(error).toBe(thrownByBinding)
    expect(error.stack).toBe(`Error: ${thrownByBinding.message}`)
  })
})

/**
 * The chunks of a build: the entry holds the catalog and the lowered unit,
 * and other chunks hold a unit the build left as it is, a locale module,
 * the locale services, and a dependency, beside a stylesheet.
 */
const bundle = {
  'assets/index.js': {
    type: 'chunk',
    fileName: 'assets/index.js',
    moduleIds: ['\0virtual:intlify/locales', resolve(root, 'src/app.ts')],
    code: 'index'
  },
  'assets/main.js': {
    type: 'chunk',
    fileName: 'assets/main.js',
    moduleIds: [resolve(root, 'src/main.ts')],
    code: 'main'
  },
  'assets/ja.js': {
    type: 'chunk',
    fileName: 'assets/ja.js',
    moduleIds: ['\0virtual:intlify/locale/ja'],
    code: 'ja'
  },
  'assets/services.js': {
    type: 'chunk',
    fileName: 'assets/services.js',
    moduleIds: ['\0virtual:intlify/services'],
    code: 'services'
  },
  'assets/vendor.js': {
    type: 'chunk',
    fileName: 'assets/vendor.js',
    moduleIds: [resolve(root, 'node_modules/vendor/index.js')],
    code: 'vendor'
  },
  'assets/style.css': { type: 'asset', fileName: 'assets/style.css', source: 'body {}' }
}

/**
 * The chunks of `bundle` and its stylesheet, written into a new directory
 * as a build writes them.
 *
 * @returns The directory.
 */
function writtenBundle(): string {
  const dir = mkdtempSync(join(tmpdir(), 'intlify-bundle-'))
  written.push(dir)
  mkdirSync(join(dir, 'assets'))
  for (const output of Object.values(bundle)) {
    writeFileSync(join(dir, output.fileName), 'code' in output ? output.code : output.source)
  }
  return dir
}

describe('writeBundle', () => {
  test('a build writes the Release manifest of the written files that hold its modules and units', () => {
    const { native, hook } = plugin()
    hook('transform')('code', resolve(root, 'src/app.ts'))
    hook('transform')('code', resolve(root, 'src/main.ts'))
    const dir = writtenBundle()
    // What is on disk, not the chunk's code, is what the manifest names.
    writeFileSync(join(dir, 'assets/ja.js'), 'ja, changed after it was made')
    hook('writeBundle').call({}, { dir }, bundle)
    expect(native.releaseManifest).toHaveBeenCalledWith(config, 'web-app', basis, [
      {
        file: 'assets/index.js',
        roles: ['catalog', 'unit'],
        locales: [],
        code: Buffer.from('index')
      },
      {
        file: 'assets/ja.js',
        roles: ['locale'],
        locales: ['ja'],
        code: Buffer.from('ja, changed after it was made')
      },
      {
        file: 'assets/services.js',
        roles: ['services'],
        locales: [],
        code: Buffer.from('services')
      }
    ])
    expect(readFileSync(join(dir, 'intlify-release.json'), 'utf8')).toBe('manifest')
  })

  test('the manifest is made once the other plugins wrote, one hook at a time', () => {
    const { instance } = plugin()
    expect(instance.writeBundle).toMatchObject({ order: 'post', sequential: true })
  })

  test('a unit lowered in an earlier build of a watch is still named', () => {
    const { native, hook } = plugin()
    hook('transform')('code', resolve(root, 'src/app.ts'))
    // The next build reuses the lowered unit without lowering it again.
    hook('buildStart')()
    hook('writeBundle').call({}, { dir: writtenBundle() }, bundle)
    expect(native.releaseManifest.mock.calls[0]?.[3][0]).toMatchObject({
      file: 'assets/index.js',
      roles: ['catalog', 'unit']
    })
  })

  test('a unit lowered again to nothing is no longer named', () => {
    const { native, hook } = plugin()
    hook('transform')('code', resolve(root, 'src/app.ts'))
    native.transformUnit.mockImplementation(() => null)
    hook('transform')('code', resolve(root, 'src/app.ts'))
    hook('writeBundle').call({}, { dir: writtenBundle() }, bundle)
    expect(native.releaseManifest.mock.calls[0]?.[3][0]).toMatchObject({
      file: 'assets/index.js',
      roles: ['catalog']
    })
  })

  test('the dev server writes no manifest', () => {
    const { native, hook } = plugin({}, 'serve')
    const dir = writtenBundle()
    hook('writeBundle').call({}, { dir }, bundle)
    expect(native.releaseManifest).not.toHaveBeenCalled()
    expect(readdirSync(dir)).not.toContain('intlify-release.json')
  })

  test('a build that writes to no directory writes no manifest', () => {
    const { native, hook } = plugin()
    hook('writeBundle').call({}, {}, bundle)
    expect(native.releaseManifest).not.toHaveBeenCalled()
  })

  test('a build whose manifest cannot be made shows the failure by its message', () => {
    const { native, hook } = plugin()
    const thrownByBinding = new Error('the Store changed during the build')
    native.releaseManifest.mockImplementation(() => {
      throw thrownByBinding
    })
    const dir = writtenBundle()
    const error = thrown(() => hook('writeBundle').call({}, { dir }, bundle))
    expect(error).toBe(thrownByBinding)
    expect(error.stack).toBe(`Error: ${thrownByBinding.message}`)
    expect(readdirSync(dir)).not.toContain('intlify-release.json')
  })
})

describe('load', () => {
  test('the catalog is the binding’s catalog module', () => {
    const { hook } = plugin()
    expect(hook('load')('\0virtual:intlify/locales')).toBe('catalog')
  })

  test('the services module is the binding’s services module', () => {
    const { native, hook } = plugin()
    expect(hook('load')('\0virtual:intlify/services')).toBe('services')
    expect(native.servicesModule).toHaveBeenCalledWith()
  })

  test("a build loads a locale's module built for production", () => {
    const { native, hook } = plugin()
    expect(hook('load')('\0virtual:intlify/locale/ja')).toBe('module:ja')
    expect(native.localeModule).toHaveBeenCalledWith(config, 'web-app', 'ja', false, basis)
  })

  test("the dev server loads a locale's module built for development", () => {
    const { native, hook } = plugin({}, 'serve')
    hook('load')('\0virtual:intlify/locale/ja')
    expect(native.localeModule).toHaveBeenCalledWith(config, 'web-app', 'ja', true, undefined)
  })

  test('another module is left to Vite', () => {
    const { hook } = plugin()
    expect(hook('load')(resolve(root, 'src/app.ts'))).toBeUndefined()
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

  test('a build warns of the diagnostics that stop nothing when it loads the catalog', () => {
    const { native, hook } = plugin()
    native.catalogModule.mockImplementation(() => ({
      code: 'catalog',
      warnings: [MARKUP],
      warned: 2,
      fallbacks: []
    }))
    const warned: string[] = []
    const code = hook('load').call(
      { warn: (message: string) => warned.push(message) },
      '\0virtual:intlify/locales'
    )
    expect(code).toBe('catalog')
    // One preparation gives the catalog and its warnings.
    expect(native.catalogModule).toHaveBeenCalledOnce()
    expect(native.catalogModule).toHaveBeenCalledWith(config, 'web-app', false, basis)
    expect(warned).toEqual([`2 diagnostic(s) stop nothing:\n  ${MARKUP_INDENTED}`])
  })

  test('a build without such diagnostics warns of nothing', () => {
    const { hook } = plugin()
    const warned: string[] = []
    hook('load').call(
      { warn: (message: string) => warned.push(message) },
      '\0virtual:intlify/locales'
    )
    expect(warned).toEqual([])
  })

  test('the dev server reports the diagnostics that stop nothing once for the same list', () => {
    const { native, hook, logged } = plugin({}, 'serve')
    native.catalogModule.mockImplementation(() => ({
      code: 'catalog',
      warnings: [MARKUP],
      warned: 2,
      fallbacks: []
    }))
    hook('load')('\0virtual:intlify/locales')
    hook('load')('\0virtual:intlify/locales')
    expect(native.catalogModule).toHaveBeenCalledWith(config, 'web-app', true, undefined)
    expect(logged).toEqual([`warn [intlify] 2 diagnostic(s) stop nothing:\n  ${MARKUP_INDENTED}`])
  })

  test('a build says what falls back to another locale, and warns of nothing for it', () => {
    const { native, hook } = plugin()
    native.catalogModule.mockImplementation(() => ({
      code: 'catalog',
      warnings: [],
      warned: 0,
      fallbacks: ['fr-CA falls back to fr for 3 messages', 'de-AT falls back to de for 1 message']
    }))
    const said: string[] = []
    hook('load').call(
      {
        info: (message: string) => said.push(`info ${message}`),
        warn: (message: string) => said.push(`warn ${message}`)
      },
      '\0virtual:intlify/locales'
    )
    expect(said).toEqual([
      'info fr-CA falls back to fr for 3 messages\n  de-AT falls back to de for 1 message\n  `intlify status` shows each'
    ])
  })

  test('a build in which nothing falls back says nothing of it', () => {
    const { hook } = plugin()
    const said: string[] = []
    hook('load').call(
      { info: (message: string) => said.push(message) },
      '\0virtual:intlify/locales'
    )
    expect(said).toEqual([])
  })

  test('the dev server says what falls back once for the same list, and again when it changes', () => {
    const { native, hook, logged } = plugin({}, 'serve')
    const fallingBack = (fallbacks: string[]) => {
      native.catalogModule.mockImplementation(() => ({
        code: 'catalog',
        warnings: [],
        warned: 0,
        fallbacks
      }))
      hook('load')('\0virtual:intlify/locales')
    }
    fallingBack(['fr-CA falls back to fr for 2 messages'])
    fallingBack(['fr-CA falls back to fr for 2 messages'])
    fallingBack(['fr-CA falls back to fr for 1 message'])
    // Nothing falls back any more, which is nothing to say.
    fallingBack([])
    expect(logged).toEqual([
      'info [intlify] fr-CA falls back to fr for 2 messages\n  `intlify status` shows each',
      'info [intlify] fr-CA falls back to fr for 1 message\n  `intlify status` shows each'
    ])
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
})

describe('transform', () => {
  test('a source unit is lowered', () => {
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
      false,
      basis
    )
  })

  test('a source unit the binding leaves as it is is not transformed', () => {
    const { native, hook } = plugin()
    expect(hook('transform')('code', resolve(root, 'src/main.ts'))).toBeUndefined()
    expect(native.transformUnit).toHaveBeenCalledTimes(1)
  })

  test('a module that is no source unit is not given to the binding', () => {
    const { native, hook } = plugin()
    expect(hook('transform')('code', resolve(root, 'node_modules/x/index.js'))).toBeUndefined()
    expect(native.transformUnit).not.toHaveBeenCalled()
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

  test('a build shows a failure by its message, without the frames that threw it', () => {
    const { native, hook } = plugin()
    const thrownByBinding = failure(declared)
    native.transformUnit.mockImplementation(() => {
      throw thrownByBinding
    })
    const error = thrown(() => hook('transform')('code', resolve(root, 'src/main.ts')))
    expect(error).toBe(thrownByBinding)
    expect(error.stack).toBe(`Error: ${thrownByBinding.message}`)
    expect(error.id).toBeUndefined()
    expect(error.loc).toBeUndefined()
  })

  test('a build leaves a thrown value other than an error as it is', () => {
    const { native, hook } = plugin()
    const value = { place: declared }
    native.transformUnit.mockImplementation(() => {
      throw value
    })
    expect(thrown(() => hook('transform')('code', resolve(root, 'src/main.ts')))).toBe(value)
    expect(value).not.toHaveProperty('stack')
  })
})

describe('hotUpdate', () => {
  beforeEach(() => {
    vi.useFakeTimers()
  })

  test('a changed unit regenerates the modules, lowers the units again and reloads', () => {
    const { update, invalidated, sent } = plugin()
    expect(update(resolve(root, 'src/app.ts'))).toEqual([])
    expect(invalidated).toEqual(['catalog-module', 'ja-module', 'app-module'])
    vi.advanceTimersByTime(100)
    expect(sent).toEqual([{ type: 'full-reload' }])
  })

  test('a changed kept file regenerates the modules, lowers the units again and reloads', () => {
    const { update, invalidated, sent } = plugin()
    expect(update(resolve(root, '.intlify/registry/current.json'))).toEqual([])
    expect(invalidated).toEqual(['catalog-module', 'ja-module', 'app-module'])
    vi.advanceTimersByTime(100)
    expect(sent).toEqual([{ type: 'full-reload' }])
  })

  test('a changed configuration regenerates the modules, lowers the units again and reloads', () => {
    const { update, invalidated, sent } = plugin()
    expect(update(config)).toEqual([])
    expect(invalidated).toEqual(['catalog-module', 'ja-module', 'app-module'])
    vi.advanceTimersByTime(100)
    expect(sent).toEqual([{ type: 'full-reload' }])
  })

  test('another file is left alone', () => {
    const { update, invalidated, sent } = plugin()
    expect(update(resolve(root, 'index.html'))).toBeUndefined()
    expect(invalidated).toEqual([])
    vi.advanceTimersByTime(100)
    expect(sent).toEqual([])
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
})

describe('configPath', () => {
  test('without a configuration given, it is intlify.config.json at the root', () => {
    expect(configPath(root, undefined)).toBe(config)
  })

  test('a given configuration is resolved from the root', () => {
    expect(configPath(root, 'config/app.json')).toBe(resolve(root, 'config/app.json'))
  })
})

describe('projectPath', () => {
  test('a file below the project root is named with `/` separators', () => {
    expect(projectPath(config, resolve(root, 'src/lib/a.ts'))).toBe('src/lib/a.ts')
  })

  test('a file outside the project root starts with `..`', () => {
    expect(projectPath(config, resolve('/elsewhere/a.ts'))).toBe('../elsewhere/a.ts')
  })
})

/** The paths the workflow's tests capture, with whether each is a unit. */
const unitPaths = JSON.parse(
  readFileSync(
    new URL('../../../crates/intlify_workflow/fixtures/unit-paths.json', import.meta.url),
    'utf8'
  )
) as { path: string; unit: boolean }[]

describe('unitPath', () => {
  test.each(unitPaths)('agrees with the workflow on $path', ({ path, unit }) => {
    expect(unitPath(config, resolve(root, path))).toBe(unit ? path : undefined)
  })

  test('a script under src is a unit, named by its path from the project root', () => {
    expect(unitPath(config, resolve(root, 'src/app.ts'))).toBe('src/app.ts')
  })

  test('the query of a module id is not part of the path', () => {
    expect(unitPath(config, `${resolve(root, 'src/lib/a.mjs')}?v=1`)).toBe('src/lib/a.mjs')
  })

  test('a declaration file is not a unit', () => {
    expect(unitPath(config, resolve(root, 'src/types.d.ts'))).toBeUndefined()
  })

  test('a file other than a script is not a unit', () => {
    expect(unitPath(config, resolve(root, 'src/style.css'))).toBeUndefined()
  })

  test('a script at the project root is not a unit', () => {
    expect(unitPath(config, resolve(root, 'vite.config.ts'))).toBeUndefined()
  })

  test('a script outside the project is not a unit', () => {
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

describe('isWatchedChange', () => {
  test('a source unit is watched', () => {
    expect(isWatchedChange(config, resolve(root, 'src/app.ts'))).toBe(true)
  })

  test('a kept file is watched', () => {
    expect(isWatchedChange(config, resolve(root, '.intlify/store/ja.json'))).toBe(true)
  })

  test('the configuration is watched', () => {
    expect(isWatchedChange(config, config)).toBe(true)
  })

  test('another file is not watched', () => {
    expect(isWatchedChange(config, resolve(root, 'index.html'))).toBe(false)
  })
})

describe('reportUntranslated', () => {
  test('a list is warned with one message per line, and becomes the reported list', () => {
    const { server, logged } = devServer()
    expect(reportUntranslated(server, ['a in ja', 'b in ja'], '')).toBe('a in ja\n  b in ja')
    expect(logged).toEqual([
      'warn [intlify] 2 message(s) show their source text until translated (run `intlify sync`):\n  a in ja\n  b in ja'
    ])
  })

  test('the list already reported is not warned again', () => {
    const { server, logged } = devServer()
    expect(reportUntranslated(server, ['a in ja'], 'a in ja')).toBe('a in ja')
    expect(logged).toEqual([])
  })

  test('an empty list becomes the reported list without a warning', () => {
    const { server, logged } = devServer()
    expect(reportUntranslated(server, [], 'a in ja')).toBe('')
    expect(logged).toEqual([])
  })

  test('before the dev server is configured, nothing is reported', () => {
    expect(reportUntranslated(undefined, ['a in ja'], '')).toBe('')
  })
})

describe('reportWarnings', () => {
  test('a list is warned with each kind under the count, and becomes the reported list', () => {
    const { server, logged } = devServer()
    const said = `3 diagnostic(s) stop nothing:\n  ${MARKUP_INDENTED}\n  page-text: Not read.\n  fix: Mark it.\n    index.html:1:8  'Inbox'`
    expect(
      reportWarnings(
        server,
        [MARKUP, "page-text: Not read.\nfix: Mark it.\n  index.html:1:8  'Inbox'"],
        3,
        ''
      )
    ).toBe(said)
    expect(logged).toEqual([`warn [intlify] ${said}`])
  })

  test('the list already reported is not warned again', () => {
    const { server, logged } = devServer()
    const said = `2 diagnostic(s) stop nothing:\n  ${MARKUP_INDENTED}`
    expect(reportWarnings(server, [MARKUP], 2, said)).toBe(said)
    expect(logged).toEqual([])
  })

  test('an empty list becomes the reported list without a warning', () => {
    const { server, logged } = devServer()
    expect(reportWarnings(server, [], 0, 'a  one')).toBe('')
    expect(logged).toEqual([])
  })

  test('before the dev server is configured, nothing is reported', () => {
    expect(reportWarnings(undefined, [MARKUP], 2, '')).toBe('')
  })
})

describe('scheduleReload', () => {
  beforeEach(() => {
    vi.useFakeTimers()
  })

  test('the page reloads once the delay has passed', () => {
    const { server, sent } = devServer()
    const pending: PendingReload = { timer: undefined }
    scheduleReload(server, pending)
    vi.advanceTimersByTime(99)
    expect(sent).toEqual([])
    vi.advanceTimersByTime(1)
    expect(sent).toEqual([{ type: 'full-reload' }])
    expect(pending.timer).toBeUndefined()
  })

  test('a reload asked for while one waits starts the wait again', () => {
    const { server, sent } = devServer()
    const pending: PendingReload = { timer: undefined }
    scheduleReload(server, pending)
    vi.advanceTimersByTime(60)
    scheduleReload(server, pending)
    vi.advanceTimersByTime(60)
    expect(sent).toEqual([])
    vi.advanceTimersByTime(40)
    expect(sent).toEqual([{ type: 'full-reload' }])
  })
})

describe('invalidateGenerated', () => {
  test('the generated modules and the units are invalidated, and nothing else', () => {
    const { server, invalidated } = devServer()
    invalidateGenerated(server, config)
    expect(invalidated).toEqual(['catalog-module', 'ja-module', 'app-module'])
  })
})
