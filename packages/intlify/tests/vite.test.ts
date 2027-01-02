import {
  mkdirSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  rmSync,
  symlinkSync,
  writeFileSync
} from 'node:fs'
import { tmpdir } from 'node:os'
import { join, resolve, sep } from 'node:path'
import { fileURLToPath } from 'node:url'

import { parseAst } from 'vite'
import { afterEach, beforeEach, describe, expect, test, vi } from 'vite-plus/test'

import { PAGE_REPORT, said } from '../src/report.ts'
import intlify, { isKept, unitPath } from '../src/vite.ts'
import {
  configPath,
  fileOf,
  forwardsWarnings,
  invalidateGenerated,
  isFile,
  isOutside,
  isWatchedChange,
  madeFrom,
  ownPath,
  pagePath,
  projectPath,
  reportDeferred,
  reportUntranslated,
  reportWarnings,
  schedule,
  unreadPath
} from '../src/watch.ts'

import type {
  Build,
  DevelopmentBuild,
  FailurePlace,
  FilesNamed,
  NativeBinding,
  ProductionBuild,
  ProjectWarnings,
  Telling,
  WarningKind,
  WordedWarnings
} from '../src/native.ts'
import type { PageReport } from '../src/report.ts'
import type { Warnings } from '../src/warnings.ts'
import type { DevServer, Pending } from '../src/watch.ts'

const root = resolve('/project')
const config = resolve(root, 'intlify.config.json')

/**
 * The pattern that excludes a test beside the code, as `init` writes it.
 *
 * @param path - A script's path below the project root.
 * @returns The pattern, when the script is a test.
 */
function testPattern(path: string): string | null {
  return path.includes('.test.') ? '**/*.test.*' : null
}

function plugin(
  options: { devCheck?: boolean; devUpdates?: boolean; stopOnWarnings?: boolean } = {},
  command: 'build' | 'serve' = 'build',
  at = root,
  resolved: {
    plugins?: readonly { name?: string }[]
    isWorker?: boolean
    env?: Readonly<Record<string, unknown>>
    server?: { ws?: false; hmr?: false; fs: { allow: string[] } }
  } = {}
) {
  // What a build makes, a production build's and the dev server's alike.
  const made = {
    transformUnit: vi.fn<Build['transformUnit']>((path, code) => ({
      unit: true,
      ...(path === 'src/app.ts' ? { code: `lowered:${code}` } : {})
    })),
    localeModule: vi.fn<Build['localeModule']>(locale => `module:${locale}`),
    catalogModule: vi.fn<Build['catalogModule']>(() => ({
      code: 'catalog',
      warnings: [],
      fallbacks: ''
    })),
    // The text of each page, and each module, the binding's words aside.
    outsideWarnings: vi.fn<Build['outsideWarnings']>((pages, modules) => [
      ...pages.map(({ path, html }) => kind(PAGE_TEXT, `${path}:1:1  ${html}`)),
      ...modules.map(({ path }) => kind(UNREAD, `${path}:1:1`))
    ])
  }
  const production = {
    ...made,
    stopping: vi.fn<ProductionBuild['stopping']>(() => []),
    passing: vi.fn<ProductionBuild['passing']>(() => []),
    deferred: vi.fn<ProductionBuild['deferred']>(() => ''),
    excludedBy: vi.fn<ProductionBuild['excludedBy']>(testPattern),
    check: vi.fn<ProductionBuild['check']>(),
    releaseManifest: vi.fn<ProductionBuild['releaseManifest']>(() => 'manifest')
  }
  const development = {
    ...made,
    changed: vi.fn<DevelopmentBuild['changed']>(),
    lookAgain: vi.fn<DevelopmentBuild['lookAgain']>(() => false),
    holds: vi.fn<DevelopmentBuild['holds']>(() => true),
    transformScript: vi.fn<DevelopmentBuild['transformScript']>((_path, code) => ({
      unit: true,
      code: `script:${code}`
    })),
    untranslated: vi.fn<DevelopmentBuild['untranslated']>(() => '1 message:\n  a in ja'),
    deferredTexts: vi.fn<DevelopmentBuild['deferredTexts']>(() => []),
    warnings: vi.fn<DevelopmentBuild['warnings']>(() => whole())
  }
  const native = {
    buildStart: vi.fn<NativeBinding['buildStart']>(() => production),
    serverStart: vi.fn<NativeBinding['serverStart']>(() => development),
    warningsText: vi.fn<NativeBinding['warningsText']>(worded),
    servicesModule: vi.fn<NativeBinding['servicesModule']>(() => 'services'),
    excludedBy: vi.fn<NativeBinding['excludedBy']>((_config, _profile, path) => testPattern(path)),
    filesNamed: vi.fn<NativeBinding['filesNamed']>(() => ({ imports: [], urls: [] })),
    devUpdate: vi.fn<NativeBinding['devUpdate']>(() => '1 continued, 0 allocated, 0 retired')
  }
  const instance = intlify({ profile: 'web-app', ...options }, () => native)
  const hook = (name: string) => {
    const value = (instance as unknown as Record<string, unknown>)[name]
    const handler = (
      typeof value === 'function' ? value : (value as { handler: unknown }).handler
    ) as (this: unknown, ...args: unknown[]) => unknown
    return function (this: unknown, ...args: unknown[]): unknown {
      return handler.apply(this ?? usual, args)
    }
  }
  const invalidated: unknown[] = []
  const logged: string[] = []
  const sent: unknown[] = []
  const listeners = new Map<string, (data: unknown) => void>()
  const server = {
    config: {
      logger: {
        info: (message: string) => logged.push(`info ${message}`),
        warn: (message: string) => logged.push(`warn ${message}`)
      },
      server: { forwardConsole: { logLevels: ['error'] }, ...resolved.server }
    },
    environments: {
      client: {
        moduleGraph: {
          idToModuleMap: new Map<string, unknown>([
            ['\0virtual:intlify/locales', 'catalog-module'],
            ['\0virtual:intlify/locale/ja', 'ja-module'],
            [resolve(root, 'src/app.ts'), 'app-module'],
            [resolve(root, 'index.html'), 'page-module'],
            [resolve(root, 'node_modules/intlify/dist/runtime.js'), 'runtime-module']
          ]),
          invalidateModule: (module: unknown) => invalidated.push(module)
        }
      }
    },
    ws: {
      send: (payload: unknown) => sent.push(payload),
      on: (event: string, listener: (data: unknown) => void) => listeners.set(event, listener)
    }
  }
  // Every hook is called for one environment, unless a test says otherwise:
  // the page's, for a dev server.
  const usual = context(command === 'serve' ? { environment: server.environments.client } : {})
  const allow = [at]
  hook('configResolved')({
    root: at,
    command,
    plugins: [],
    isWorker: false,
    env: { DEV: false, PROD: true },
    server: { fs: { allow } },
    ...resolved
  })
  hook('configureServer')(server)
  // Vite begins a build, and the dev server, with this hook.
  hook('buildStart')()
  // The dev server tells each of its environments, the page's first.
  const update = (
    file: string,
    type: 'create' | 'update' | 'delete' = 'update',
    environment = 'client'
  ) => hook('hotUpdate').call({ environment: { name: environment } }, { type, file, server })
  // What a page of the dev server sends, and the texts it shows as it reports them.
  const send = (data: unknown): void => listeners.get(PAGE_REPORT)?.(data)
  const report = (...texts: string[]): PageReport => {
    const told: PageReport = {
      page: '/',
      lang: 'ja',
      texts: texts.map(text => ({ text, element: 'main > p', attribute: null }))
    }
    send(told)
    return told
  }
  return {
    instance,
    native,
    made,
    production,
    development,
    hook,
    update,
    report,
    send,
    server,
    allow,
    invalidated,
    logged,
    sent
  }
}

/** The environment a hook is called for when a test names none. */
const client = {}

/**
 * A plugin context, as the build tool gives one to each hook.
 *
 * @param options - What it is asked for besides.
 * @param options.environment - The environment the hook is called for.
 * @param options.watching - Whether the build watches.
 * @param options.modules - The code of each module the build read, by its ID.
 * @param options.importers - The IDs of the modules that import each.
 * @returns The context, with what a hook warned of, and what it asked to watch.
 */
function context({
  environment = client,
  watching = false,
  modules = {},
  importers = {}
}: {
  environment?: object
  watching?: boolean
  modules?: Record<string, string>
  importers?: Record<string, string[]>
} = {}) {
  const said: string[] = []
  const watched: string[] = []
  return {
    said,
    watched,
    environment,
    meta: { rolldownVersion: '1.0.0', watchMode: watching },
    warn: (message: string) => said.push(message),
    info: (message: string) => said.push(`info ${message}`),
    addWatchFile: (path: string) => watched.push(path),
    getModuleIds: () => Object.keys(modules).values(),
    getModuleInfo: (id: string) =>
      id in modules ? { code: modules[id], importers: importers[id] ?? [] } : null,
    parse: parseAst
  }
}

/**
 * A kind of warning, as the binding gives it.
 *
 * @param reason - Its code.
 * @param places - Each place it is at, with the text there.
 * @returns The kind.
 */
function kind(reason: string, ...places: string[]): WarningKind {
  return {
    reason,
    meaning: `It is ${reason}.`,
    fix: 'Fix it.',
    places: places.map(shown => {
      const [, path = '', line, column, text = ''] =
        /^(.+):(\d+):(\d+)(?: {2}(.*))?$/su.exec(shown) ?? []
      return {
        path,
        line: Number(line),
        column: Number(column),
        text,
        subject: `${path}  ${text}`
      }
    })
  }
}

/**
 * What the integration gives the binding to word.
 *
 * @param part - What of it differs from warnings that stop nothing, all of the project's own among
 *   them, for a reader who was told of none before.
 * @returns All of it.
 */
function telling(part: Partial<Telling>): Telling {
  const none = { listed: [], outside: [], beside: [] }
  return { ...none, stops: false, news: undefined, stopsCommands: false, ...part }
}

/**
 * What the fake binding says of warnings, whose own words Rust tests.
 *
 * @param telling - The warnings.
 * @returns A line for each place, with the list it was given in, and nothing left out.
 */
function worded({ listed, outside, stops, news, stopsCommands }: Telling): WordedWarnings {
  const lines = (list: string, kinds: readonly WarningKind[]) =>
    kinds.flatMap(({ reason, places }) =>
      places.map(
        ({ path, line, column, text }) => `${list} ${reason} ${path}:${line}:${column}  ${text}`
      )
    )
  const text = [
    `${news === undefined ? '' : `${news} new, `}${stops ? 'stops a build' : 'stops nothing'}`,
    ...(stopsCommands ? ['no command runs'] : []),
    ...lines('project', listed),
    ...lines('outside', outside)
  ].join('\n')
  return { text, unsaid: [] }
}

/**
 * What the integration logs of warnings that stop nothing.
 *
 * @param project - Those of the project.
 * @param outside - Those only the build tool finds.
 * @returns The text of the fake binding.
 */
function warned(project: WarningKind[], outside: WarningKind[] = []): string {
  return worded(telling({ listed: project, outside })).text
}

/**
 * What the integration logs of warnings that stop nothing, to a reader it told of others before.
 *
 * @param project - Those of the project.
 * @param outside - Those only the build tool finds.
 * @param news - How many of their places are news, where that is not each.
 * @returns The text of the fake binding.
 */
function warnedAgain(
  project: WarningKind[],
  outside: WarningKind[] = [],
  news = [...project, ...outside].flatMap(({ places }) => places).length
): string {
  return worded(telling({ listed: project, outside, news })).text
}

/**
 * What a production build that stops at warnings says.
 *
 * @param project - Those of the project.
 * @param outside - Those only the build tool finds.
 * @returns The text of the fake binding.
 */
function stopped(project: WarningKind[], outside: WarningKind[] = []): string {
  return worded(telling({ listed: project, outside, stops: true })).text
}

/**
 * What the binding warns a dev server of when a build can be made.
 *
 * @param kinds - The warnings.
 * @returns All of them.
 */
function whole(...kinds: WarningKind[]): ProjectWarnings {
  return { kinds, whole: true, stopsCommands: false, deferred: '' }
}

const PAGE_TEXT = 'page-text'
const UNREAD = 'module-unread'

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

/** A kind of warning of the project's sources, at two places. */
const MARKUP = kind(
  'markup-not-assembled',
  "src/app.ts:3:15  'Read {#b}this{/b}'",
  "src/app.ts:9:15  'And {#b}that{/b}'"
)
/** One of the project's page. */
const INBOX = kind(PAGE_TEXT, "index.html:1:8  'Inbox'")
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
 * @param connection - What of its connection to the pages is turned off.
 * @param checks - The modules it has served to check a page.
 * @returns The server, and what it logged, invalidated and sent.
 */
function devServer(
  connection: { ws?: false; hmr?: false } = {},
  checks: [id: string, module: string][] = []
) {
  const logged: string[] = []
  const invalidated: unknown[] = []
  const sent: unknown[] = []
  const served = (modules: [id: string, module: string][]) => ({
    moduleGraph: {
      idToModuleMap: new Map<string, unknown>(modules),
      invalidateModule: (module: never) => invalidated.push(module)
    }
  })
  const server: DevServer = {
    config: {
      logger: {
        info: (message: string) => logged.push(`info ${message}`),
        warn: (message: string) => logged.push(`warn ${message}`)
      },
      server: connection
    },
    environments: {
      client: served([
        ['\0virtual:intlify/locales', 'catalog-module'],
        ['\0virtual:intlify/locale/ja', 'ja-module'],
        [resolve(root, 'src/app.ts'), 'app-module'],
        [resolve(root, 'index.html'), 'page-module'],
        ...checks
      ]),
      ssr: served([]),
      // One an application adds, such as for a worker at the edge.
      edge: served([
        ['\0virtual:intlify/locale/ja', 'ja-module at the edge'],
        [resolve(root, 'src/edge.ts'), 'edge-module'],
        [resolve(root, 'server/edge.ts'), 'server-module']
      ])
    },
    ws: { send: (payload: unknown) => sent.push(payload), on: () => {} }
  }
  return { server, logged, invalidated, sent }
}

describe('config', () => {
  test('keeps the runtime out of dependency pre-bundling', () => {
    const { hook } = plugin()
    expect(hook('config')()).toEqual({ optimizeDeps: { exclude: ['intlify'] } })
  })
})

describe('configResolved', () => {
  test('the dev server serves the files of this package, wherever it is linked from', () => {
    const { allow } = plugin({}, 'serve')
    const directory = fileURLToPath(new URL('../src', import.meta.url))
      .split(sep)
      .join('/')
    expect(allow).toEqual([root, directory])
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

  test.each(['passed', 'page'])(
    "the module a page of the dev server is checked with, %s, is this package's own",
    name => {
      const { hook } = plugin({}, 'serve')
      const beside = resolve(import.meta.dirname, `../src/${name}.js`)
        .split(sep)
        .join('/')
      expect(hook('resolveId')(`virtual:intlify/${name}`)).toBe(beside)
    }
  )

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
   * @param how - How the hook is called.
   * @param how.external - Whether Vite resolves it as external.
   * @param how.options - The options the hook is given.
   * @param how.command - Whether a build or the dev server calls it.
   * @param how.at - The project's root.
   * @returns What the hook returned, and the context it was called with.
   */
  function resolving(
    id: string,
    importer: string | undefined,
    resolved: string | null,
    {
      external = false,
      options = {},
      command = 'build',
      at = root
    }: { external?: boolean; options?: object; command?: 'build' | 'serve'; at?: string } = {}
  ) {
    const { hook } = plugin({}, command, at)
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

  test('an excluded script, which is no unit, imports a unit through an alias', () => {
    const { result, context } = resolving(
      '@/inbox',
      resolve(root, 'src/inbox.test.ts'),
      resolve(root, 'src/inbox.ts')
    )
    expect(result).toBeUndefined()
    expect(context.resolve).not.toHaveBeenCalled()
  })

  test('an excluded script a unit imports through an alias is no unit to import by a relative path', async () => {
    const { result } = resolving(
      '@/inbox.test',
      resolve(root, 'src/app.ts'),
      resolve(root, 'src/inbox.test.ts')
    )
    await expect(result).resolves.toBeUndefined()
  })

  /**
   * Ask for the unit `src/worker.ts` for the unit `src/app.ts`, as the dev
   * server does for an import that an alias has led there, and for a file the
   * unit names by its URL.
   *
   * @param named - What the binding says `src/app.ts` names.
   * @param how - How it is asked.
   * @param how.command - Whether a build or the dev server asks.
   * @param how.importer - The importing unit, when it is another.
   * @returns What the hook returned, what it asked in turn, and the binding.
   */
  function asking(
    { imports = [], urls = [] }: Partial<FilesNamed>,
    {
      command = 'serve',
      importer = 'src/app.ts'
    }: { command?: 'build' | 'serve'; importer?: string } = {}
  ) {
    const at = projectWith('export {}\n')
    const worker = join(at, 'src/worker.ts')
    const { native, hook } = plugin({}, command, at)
    native.filesNamed.mockReturnValue({ imports, urls })
    const led: Record<string, string> = {
      [worker]: worker,
      './worker': worker,
      '/src/worker.ts': worker,
      '@/worker': worker,
      '@/worker.ts?worker': `${worker}?worker`,
      '@/other': join(at, 'src/other.ts')
    }
    const context = {
      resolve: vi.fn<
        (id: string, importer: string, options: object) => Promise<{ id: string } | null>
      >(async id => (id in led ? { id: led[id] } : null)),
      error: (message: string) => {
        throw new Error(message)
      }
    }
    const result = hook('resolveId').call(context, worker, join(at, importer), {})
    return { result, context, native, worker, app: join(at, 'src/app.ts') }
  }

  test.each([
    './worker.ts',
    './worker',
    'worker.ts',
    '../src/worker.ts?v=1#top',
    './worker.ts?url',
    '/src/worker.ts',
    '@/worker'
  ])('the dev server asks for a file named by its URL, which is no import: %s', async url => {
    await expect(asking({ urls: ['./other.ts', url] }).result).resolves.toBeUndefined()
  })

  test.each([
    ['nothing by its URL', []],
    ['another file by its URL', ['./other.ts', '@/other', 'missing']]
  ])('the dev server stops at an import of a unit that names %s', async (_named, urls) => {
    await expect(asking({ imports: ['@/worker'], urls }).result).rejects.toThrow(
      'src/app.ts imports the source unit src/worker.ts through an alias or a path mapping, which Intlify does not follow; import it by a relative path, such as "./worker.ts"'
    )
  })

  test('the dev server stops at what only another plugin can have asked for', async () => {
    await expect(asking({}).result).rejects.toThrow('through an alias or a path mapping')
  })

  test('the dev server stops at an import through an alias of a file also named by its URL', async () => {
    const both = { imports: ['vite', '@/other', '@/worker'], urls: ['./worker.ts'] }
    await expect(asking(both).result).rejects.toThrow('through an alias or a path mapping')
  })

  test.each(['./worker', '@/other', '@/worker.ts?worker', 'vite'])(
    'an import that Intlify follows, or that leads to no such unit, leaves the file to its URL: %s',
    async specifier => {
      const both = { imports: [specifier], urls: ['./worker.ts'] }
      await expect(asking(both).result).resolves.toBeUndefined()
    }
  )

  test('the unit is read as its file holds it, at its path below the project root', async () => {
    const { result, native } = asking({ urls: ['./worker.ts'] })
    await result
    expect(native.filesNamed.mock.calls).toEqual([['src/app.ts', 'export {}\n']])
  })

  test('the dev server stops at the import of a unit whose file cannot be read', async () => {
    const { result, native } = asking({ urls: ['./worker.ts'] }, { importer: 'src/gone.ts' })
    await expect(result).rejects.toThrow('through an alias or a path mapping')
    expect(native.filesNamed).not.toHaveBeenCalled()
  })

  test('what the hook asks in turn is marked, and is left to Vite', async () => {
    const { result, context, worker, app } = asking({ urls: ['@/worker'] })
    await result
    const [, marked] = context.resolve.mock.calls
    expect(marked).toEqual(['@/worker', app, { skipSelf: true, custom: { intlify: true } }])
    const { hook } = plugin({}, 'serve', resolve(app, '../..'))
    expect(hook('resolveId').call(context, worker, app, marked[2])).toBeUndefined()
    expect(context.resolve).toHaveBeenCalledTimes(2)
  })

  test('a build asks for no file named by its URL, so what it asks for is an import', async () => {
    const { result, native } = asking({ urls: ['./worker.ts'] }, { command: 'build' })
    await expect(result).rejects.toThrow('through an alias or a path mapping')
    expect(native.filesNamed).not.toHaveBeenCalled()
  })
})

describe('buildStart', () => {
  test('a build begins from what the binding says it read', () => {
    const { native } = plugin()
    expect(native.buildStart).toHaveBeenCalledOnce()
    expect(native.buildStart).toHaveBeenCalledWith(config, 'web-app')
  })

  test('the dev server begins no build', () => {
    const { native, hook } = plugin({}, 'serve')
    hook('load')('\0virtual:intlify/locale/ja')
    expect(native.buildStart).not.toHaveBeenCalled()
  })

  test('every module of a build is made from the build it began', () => {
    const { native, production, hook } = plugin()
    for (const id of ['src/app.ts', 'src/main.ts'].map(path => resolve(root, path))) {
      hook('transform')('code', id)
    }
    for (const id of ['locales', 'locale/en', 'locale/ja']) {
      hook('load')(`\0virtual:intlify/${id}`)
    }
    hook('buildEnd')()
    hook('writeBundle')({ dir: writtenBundle() }, bundle)
    expect(native.buildStart).toHaveBeenCalledOnce()
    expect(production.transformUnit).toHaveBeenCalledTimes(2)
    expect(production.localeModule.mock.calls).toEqual([['en'], ['ja']])
    expect(production.catalogModule).toHaveBeenCalledOnce()
  })

  test('each environment makes its modules from the build it began', () => {
    const { native, production, hook } = plugin()
    const page = context({ environment: {} })
    const ssr = context({ environment: {} })
    for (const [build, name] of [
      [page, 'page'],
      [ssr, 'ssr']
    ] as const) {
      native.buildStart.mockReturnValueOnce({ ...production, localeModule: () => name })
      hook('buildStart').call(build)
    }
    const load = hook('load')
    expect(load.call(page, '\0virtual:intlify/locale/ja')).toBe('page')
    expect(load.call(ssr, '\0virtual:intlify/locale/ja')).toBe('ssr')
  })

  test('each build of a watch makes its modules from the project as it is then', () => {
    const { native, production, hook } = plugin()
    native.buildStart.mockReturnValueOnce({ ...production, localeModule: () => 'again' })
    hook('buildStart')()
    expect(hook('load')('\0virtual:intlify/locale/ja')).toBe('again')
  })

  test('an environment that was not told that its build begins has one begun, once', () => {
    const { native, hook } = plugin()
    const build = context({ environment: {} })
    hook('load').call(build, '\0virtual:intlify/locale/ja')
    hook('transform').call(build, 'code', app)
    // The usual environment began its own.
    expect(native.buildStart).toHaveBeenCalledTimes(2)
  })

  test('a build that cannot begin shows the failure by its message', () => {
    const { native, hook } = plugin()
    const thrownByBinding = failure(declared)
    native.buildStart.mockImplementation(() => {
      throw thrownByBinding
    })
    const error = thrown(() => hook('buildStart')())
    expect(error).toBe(thrownByBinding)
    expect(error.stack).toBe(`Error: ${thrownByBinding.message}\n`)
  })

  test('a build warns where it begins of what it goes on with', () => {
    const { production, hook } = plugin()
    production.passing.mockReturnValue([MARKUP])
    const build = context()
    hook('buildStart').call(build)
    expect(build.said).toEqual([warned([MARKUP])])
    hook('buildEnd').call(build)
    expect(build.said).toHaveLength(1)
  })

  test('a build says where it begins how much is put off, and warns of nothing for it', () => {
    const { production, hook } = plugin()
    production.passing.mockReturnValue([MARKUP])
    production.deferred.mockReturnValue('Deferred: 2 places in 1 file')
    const build = context()
    hook('buildStart').call(build)
    hook('buildEnd').call(build)
    expect(build.said).toEqual([warned([MARKUP]), 'info Deferred: 2 places in 1 file'])
  })

  test('a build that warns of nothing says nothing where it begins', () => {
    const { hook } = plugin()
    const build = context()
    hook('buildStart').call(build)
    expect(build.said).toEqual([])
  })

  test('a build reads its modules before it stops at what the project warns of', () => {
    const { production, hook } = plugin()
    production.stopping.mockReturnValue([INBOX])
    production.passing.mockReturnValue([MARKUP])
    const build = context()
    hook('buildStart').call(build)
    expect(build.said).toEqual([warned([MARKUP])])
    const error = thrown(() => hook('buildEnd').call(build))
    expect(error.message).toBe(stopped([INBOX]))
    // The frames that threw it say nothing about the application.
    expect(error.stack).toBe(`Error: ${error.message}\n`)
  })

  test('the commands that list the warnings read the project the build reads', () => {
    const { native, production, hook } = plugin()
    production.stopping.mockReturnValue([INBOX])
    production.passing.mockReturnValue([MARKUP])
    hook('buildStart')()
    thrown(() => hook('buildEnd')())
    // They list what the build goes on with beside what it stops at.
    const beside = [INBOX, MARKUP]
    expect(native.warningsText.mock.calls).toEqual([
      [telling({ listed: [MARKUP], beside }), config, 'web-app'],
      [telling({ listed: [INBOX], beside, stops: true }), config, 'web-app']
    ])
  })

  test('a build told not to stop at warnings gives them and goes on', () => {
    const { production, hook } = plugin({ stopOnWarnings: false })
    production.stopping.mockReturnValue([INBOX])
    const build = context()
    hook('buildStart').call(build)
    hook('buildEnd').call(build)
    expect(build.said).toEqual([warned([INBOX])])
  })

  test("a worker's build leaves the project's warnings to the application's", () => {
    const { made, production, hook } = plugin({}, 'build', root, { isWorker: true })
    production.stopping.mockReturnValue([INBOX])
    production.passing.mockReturnValue([MARKUP])
    production.deferred.mockReturnValue('Deferred: 2 places in 1 file')
    const build = context()
    hook('buildStart').call(build)
    hook('buildEnd').call(build)
    expect(build.said).toEqual([])
    // It is made from the same state of the project.
    hook('load').call(build, '\0virtual:intlify/locale/ja')
    expect(made.localeModule).toHaveBeenCalledWith('ja')
  })

  test('a build that watches is made again when what it is made from changes, whatever stopped it', () => {
    const project = projectWith('export {}\n')
    const { native, hook } = plugin({}, 'build', project)
    native.buildStart.mockImplementation(() => {
      throw failure(declared)
    })
    const build = context({ watching: true })
    thrown(() => hook('buildStart').call(build))
    expect(build.watched).toEqual(madeFrom(join(project, 'intlify.config.json')))
    expect(build.watched).toContain(join(project, 'src/app.ts'))
  })

  test('a build that watches and stops at its end names what to watch, with the modules it read', () => {
    const { production, hook } = plugin({}, 'build', projectWith('export {}\n'))
    production.stopping.mockReturnValue([INBOX])
    const read = { modules: { '/project/about.html': '', '/project/lib/banner.ts': '' } }
    hook('buildStart')()
    const { watchFiles } = thrown(() =>
      hook('buildEnd').call(context({ watching: true, ...read }))
    ) as { watchFiles?: string[] }
    expect(watchFiles).toEqual([
      ...['intlify.config.json', 'index.html', 'src', 'src/app.ts', '.intlify'].map(path =>
        join(written[0], path)
      ),
      '/project/about.html',
      '/project/lib/banner.ts'
    ])
    expect(thrown(() => hook('buildEnd').call(context(read)))).not.toHaveProperty('watchFiles')
  })

  test("a worker's build asks to be made again, as it is not told whether a build watches", () => {
    const project = projectWith('export {}\n')
    const { hook } = plugin({}, 'build', project, { isWorker: true })
    const build = context()
    hook('buildStart').call(build)
    expect(build.watched).toEqual(madeFrom(join(project, 'intlify.config.json')))
  })

  test('a build that does not watch asks to watch nothing', () => {
    const { hook } = plugin({}, 'build', projectWith('export {}\n'))
    const build = context()
    hook('buildStart').call(build)
    expect(build.watched).toEqual([])
  })
})

describe('buildEnd', () => {
  /**
   * A build during which the Store changes, which warns of the text of its
   * page besides.
   *
   * @param at - The project's root.
   * @returns The build, as {@link plugin} gives it, and what the binding throws.
   */
  function changing(at = root) {
    const build = plugin({}, 'build', at)
    const changed = new Error('the Store changed during the build')
    build.production.stopping.mockReturnValue([INBOX])
    build.production.check.mockImplementation(() => {
      throw changed
    })
    build.hook('buildStart')()
    return { ...build, changed }
  }

  test('a build looks once whether the project is as it was where the build began', () => {
    const { production, hook } = plugin()
    hook('transform')('code', app)
    hook('load')('\0virtual:intlify/locales')
    expect(production.check).not.toHaveBeenCalled()
    hook('buildEnd')()
    expect(production.check).toHaveBeenCalledOnce()
  })

  test('a build during which the project changed stops at that, whatever it warns of', () => {
    const { hook, changed } = changing()
    const error = thrown(() => hook('buildEnd')())
    expect(error).toBe(changed)
    expect(error.stack).toBe(`Error: ${changed.message}\n`)
    expect(error).not.toHaveProperty('watchFiles')
  })

  test('a build that watches is made again once what stopped it changes', () => {
    const project = projectWith('export {}\n')
    const { hook, changed } = changing(project)
    const build = context({ watching: true, modules: { '/project/about.html': '' } })
    expect(thrown(() => hook('buildEnd').call(build))).toBe(changed)
    expect(changed).toMatchObject({
      watchFiles: [...madeFrom(join(project, 'intlify.config.json')), '/project/about.html']
    })
  })

  test('a build that failed does not look at the project again', () => {
    const { production, hook } = changing()
    hook('buildEnd')(new Error('failed'))
    expect(production.check).not.toHaveBeenCalled()
  })
})

describe('transformIndexHtml', () => {
  const about = resolve(root, 'about.html')

  test('a page is read as its file holds it, before another plugin changes it', () => {
    expect(plugin().instance.transformIndexHtml).toMatchObject({ order: 'pre' })
  })

  test('a build stops once it has read its modules at the text of another page it serves', () => {
    const { hook, made } = plugin()
    expect(hook('transformIndexHtml')('<h1>About</h1>', { filename: about })).toBeUndefined()
    expect(thrown(() => hook('buildEnd')()).message).toBe(
      stopped([], [kind(PAGE_TEXT, 'about.html:1:1  <h1>About</h1>')])
    )
    expect(made.outsideWarnings).toHaveBeenCalledWith(
      [{ path: 'about.html', html: '<h1>About</h1>' }],
      []
    )
  })

  test('a page is given as it is, blank lines and all, for its places to be counted in', () => {
    const { hook, made } = plugin()
    const html = '\n\n<h1>About</h1>\n'
    hook('transformIndexHtml')(html, { filename: about })
    thrown(() => hook('buildEnd')())
    expect(made.outsideWarnings).toHaveBeenCalledWith([{ path: 'about.html', html }], [])
  })

  test("a build stops once, naming the text of every page with the project's warnings", () => {
    const { production, hook } = plugin()
    production.stopping.mockReturnValue([INBOX, MARKUP])
    hook('buildStart')()
    hook('transformIndexHtml')('<h1>About</h1>', { filename: about })
    expect(thrown(() => hook('buildEnd')()).message).toBe(
      stopped([INBOX, MARKUP], [kind(PAGE_TEXT, 'about.html:1:1  <h1>About</h1>')])
    )
  })

  test("the project's own index.html is left to the project's warnings", () => {
    const project = projectWith('export {}\n')
    writeFileSync(join(project, 'index.html'), '<h1>Inbox</h1>')
    const { hook, made } = plugin({}, 'build', project)
    // Vite and the plugins before this one may have changed what it holds.
    hook('transformIndexHtml')('<h1>Inbox</h1><script nonce="x"></script>', {
      filename: join(project, 'index.html')
    })
    hook('buildEnd')()
    expect(made.outsideWarnings).not.toHaveBeenCalled()
  })

  test('an index.html that no file of the project holds is a page of its own', () => {
    const { hook, made } = plugin({}, 'build', projectWith('export {}\n'))
    const filename = resolve(written[0], 'index.html')
    hook('transformIndexHtml')('<h1>Inbox</h1>', { filename })
    thrown(() => hook('buildEnd')())
    expect(made.outsideWarnings).toHaveBeenCalledWith(
      [{ path: 'index.html', html: '<h1>Inbox</h1>' }],
      []
    )
  })

  test('a build says nothing of another page without text', () => {
    const { hook, made } = plugin()
    made.outsideWarnings.mockReturnValue([])
    hook('transformIndexHtml')('<p id="app"></p>', { filename: about })
    const build = context()
    hook('buildEnd').call(build)
    expect(made.outsideWarnings).toHaveBeenCalledOnce()
    expect(build.said).toEqual([])
  })

  test('a build starts nothing of a dev server for a page', () => {
    vi.useFakeTimers()
    const { native, hook } = plugin()
    hook('transformIndexHtml')('<h1>About</h1>', { filename: about })
    vi.advanceTimersByTime(100)
    expect(native.serverStart).not.toHaveBeenCalled()
  })

  test('a build of a watch says nothing of a page only the build before it served', () => {
    const { hook, made } = plugin()
    hook('transformIndexHtml')('<h1>About</h1>', { filename: about })
    hook('buildStart')()
    hook('buildEnd')()
    expect(made.outsideWarnings).not.toHaveBeenCalled()
  })

  test('a build told not to stop at warnings warns of another page and goes on', () => {
    const { hook } = plugin({ stopOnWarnings: false })
    hook('transformIndexHtml')('<h1>About</h1>', { filename: about })
    const build = context()
    hook('buildEnd').call(build)
    expect(build.said).toEqual([warned([], [kind(PAGE_TEXT, 'about.html:1:1  <h1>About</h1>')])])
  })

  test('a build that failed says nothing more at its end', () => {
    const { hook, made, production } = plugin()
    production.stopping.mockReturnValue([INBOX])
    hook('buildStart')()
    hook('transformIndexHtml')('<h1>About</h1>', { filename: about })
    hook('buildEnd')(new Error('failed'))
    expect(made.outsideWarnings).not.toHaveBeenCalled()
  })

  test('the page of one environment stops no other', () => {
    const { hook, made } = plugin()
    const ssr = context({ environment: {} })
    const page = context()
    hook('buildStart').call(page)
    hook('buildStart').call(ssr)
    hook('transformIndexHtml').call(page, '<h1>About</h1>', { filename: about })
    hook('buildEnd').call(ssr)
    expect(made.outsideWarnings).not.toHaveBeenCalled()
    expect(thrown(() => hook('buildEnd').call(page)).message).toContain('about.html:1:1')
  })

  test('what a page holds is told by the build of its environment', () => {
    const { native, production, hook } = plugin()
    const [page, ssr] = [context({ environment: {} }), context({ environment: {} })]
    native.buildStart.mockReturnValueOnce({
      ...production,
      outsideWarnings: () => [kind(PAGE_TEXT, 'about.html:1:1  Left by its author')]
    })
    hook('buildStart').call(page)
    hook('buildStart').call(ssr)
    hook('transformIndexHtml').call(page, '<h1>About</h1>', { filename: about })
    expect(thrown(() => hook('buildEnd').call(page)).message).toContain('Left by its author')
  })

  test('a build tool that names no environment for a page means the build that began last', () => {
    const { hook } = plugin()
    const build = context({ environment: {} })
    hook('buildStart').call(build)
    hook('transformIndexHtml').call({}, '<h1>About</h1>', { filename: about })
    expect(thrown(() => hook('buildEnd').call(build)).message).toContain('about.html:1:1')
  })
})

describe('generateBundle', () => {
  const banner = resolve(root, 'lib/banner.ts')
  const label = resolve(root, 'lib/label.ts')

  /**
   * A bundle of one chunk.
   *
   * @param ids - The IDs of the modules the chunk holds code of.
   * @returns The bundle.
   */
  function bundleOf(...ids: string[]): object {
    return {
      'index.js': {
        type: 'chunk',
        modules: Object.fromEntries(
          ids.map(id => [id, { renderedLength: 9, code: 'title.textContent = "OK"' }])
        )
      },
      'style.css': { type: 'asset' }
    }
  }

  test('a build stops at a module its bundle holds and no analysis reads', () => {
    const { hook, made } = plugin()
    expect(hook('transform')('code', banner)).toBeUndefined()
    // Which modules the bundle holds is not known before.
    hook('buildEnd')()
    const error = thrown(() => hook('generateBundle')({}, bundleOf(banner)))
    expect(error.message).toBe(stopped([], [kind(UNREAD, 'lib/banner.ts:1:1')]))
    expect(made.outsideWarnings).toHaveBeenCalledOnce()
    expect(made.outsideWarnings).toHaveBeenCalledWith([], [{ path: 'lib/banner.ts' }])
    expect(made.transformUnit).not.toHaveBeenCalled()
  })

  test('a module is told of by the build of its environment', () => {
    const { native, production, hook } = plugin()
    const [page, ssr] = [context({ environment: {} }), context({ environment: {} })]
    native.buildStart.mockReturnValueOnce({
      ...production,
      outsideWarnings: () => [kind(UNREAD, 'lib/banner.ts:1:1  As its build says')]
    })
    hook('buildStart').call(page)
    hook('buildStart').call(ssr)
    hook('transform').call(page, 'code', banner)
    const error = thrown(() => hook('generateBundle').call(page, {}, bundleOf(banner)))
    expect(error.message).toContain('As its build says')
  })

  test('a build goes on when its bundle holds nothing of the module', () => {
    const { hook, made } = plugin()
    hook('transform')('code', banner)
    const build = context({ modules: { [banner]: "export const start = () => 'Dev'" } })
    hook('generateBundle').call(build, {}, bundleOf(label))
    expect(made.outsideWarnings).not.toHaveBeenCalled()
  })

  test('a build stops at a module whose constant the bundle holds elsewhere', () => {
    const { hook } = plugin()
    hook('transform')('code', label)
    const code = "import { label } from './label.ts'\ntitle.textContent = label"
    const build = context({
      modules: { [label]: "export const label = 'OK'", [banner]: code },
      importers: { [label]: [banner] }
    })
    const error = thrown(() => hook('generateBundle').call(build, {}, bundleOf(banner)))
    expect(error.message).toContain('lib/label.ts:1:1')
  })

  test.each([
    ['for production', { DEV: false, PROD: true }, 'PROD'],
    ['that is not for production', { DEV: true, PROD: false }, 'DEV']
  ])('a build %s stops at a constant that its own branch shows', (_kind, env, name) => {
    const { hook } = plugin({}, 'build', root, { env })
    hook('transform')('code', label)
    const use = `if (import.meta.env.${name}) title.textContent = label`
    const build = context({
      modules: {
        [label]: "export const label = 'OK'",
        [banner]: `import { label } from './label.ts'\n${use}`
      },
      importers: { [label]: [banner] }
    })
    const error = thrown(() => hook('generateBundle').call(build, {}, bundleOf(banner)))
    expect(error.message).toContain('lib/label.ts:1:1')
  })

  test.each([
    ['for production', { DEV: false, PROD: true }, 'DEV'],
    ['that is not for production', { DEV: true, PROD: false }, 'PROD']
  ])('a build %s goes on past a constant that only another shows', (_kind, env, name) => {
    const { hook, made } = plugin({}, 'build', root, { env })
    hook('transform')('code', label)
    const use = `if (import.meta.env.${name}) log(label)\ntitle.textContent = 'OK'`
    const build = context({
      modules: {
        [label]: "export const label = 'OK'",
        [banner]: `import { label } from './label.ts'\n${use}`
      },
      importers: { [label]: [banner] }
    })
    hook('generateBundle').call(build, {}, bundleOf(banner))
    expect(made.outsideWarnings).not.toHaveBeenCalled()
  })

  test('a build goes on when its bundle holds no constant of the module', () => {
    const { hook, made } = plugin()
    hook('transform')('code', label)
    const build = context({ modules: { [label]: "export const label = 'Dev panel'" } })
    hook('generateBundle').call(build, {}, bundleOf(banner))
    expect(made.outsideWarnings).not.toHaveBeenCalled()
  })

  test('a build told not to stop warns of the module once, however many formats it writes', () => {
    const { hook } = plugin({ stopOnWarnings: false })
    hook('transform')('code', banner)
    const build = context()
    hook('generateBundle').call(build, {}, bundleOf(banner))
    hook('generateBundle').call(build, {}, bundleOf(banner))
    expect(build.said).toEqual([warned([], [kind(UNREAD, 'lib/banner.ts:1:1')])])
  })

  test('a build logs nothing of the module while it reads it', () => {
    vi.useFakeTimers()
    const { development, hook } = plugin()
    hook('transform')('code', banner)
    vi.advanceTimersByTime(100)
    expect(development.warnings).not.toHaveBeenCalled()
  })

  test('a build that read no such module asks for nothing', () => {
    const { hook, made } = plugin()
    hook('transform')('code', app)
    hook('generateBundle')({}, bundleOf(app))
    expect(made.outsideWarnings).not.toHaveBeenCalled()
  })

  test('a build of a watch says nothing of a module only the build before it read', () => {
    const { hook, made } = plugin()
    hook('transform')('code', banner)
    hook('buildStart')()
    hook('generateBundle')({}, bundleOf())
    expect(made.outsideWarnings).not.toHaveBeenCalled()
  })

  test('the module of one environment stops no other', () => {
    const { hook, made } = plugin()
    const ssr = context({ environment: {} })
    const page = context()
    hook('buildStart').call(page)
    hook('transform').call(page, 'code', banner)
    // It begins while the other is still being built.
    hook('buildStart').call(ssr)
    hook('generateBundle').call(ssr, {}, bundleOf(app))
    expect(made.outsideWarnings).not.toHaveBeenCalled()
    const error = thrown(() => hook('generateBundle').call(page, {}, bundleOf(banner)))
    expect(error.message).toContain('lib/banner.ts:1:1')
  })

  test('the dev server stops at no bundle', () => {
    const { hook, made } = plugin({}, 'serve')
    hook('transform')('code', banner)
    hook('generateBundle')({}, bundleOf(banner))
    expect(made.outsideWarnings).not.toHaveBeenCalled()
  })
})

describe('the log of the dev server', () => {
  const about = 'about.html'
  const lib = 'lib/banner.ts'

  beforeEach(() => {
    vi.useFakeTimers()
  })

  /**
   * A dev server of a project on disk whose page and module `about.html`
   * and `lib/banner.ts` are, once it logged what it starts with.
   *
   * @param project - The project's warnings where the server starts.
   * @param plugins - The other plugins of the server.
   * @returns The server, as {@link plugin} gives it, and the project's root.
   */
  function serving(project: WarningKind[] = [], plugins: readonly { name?: string }[] = []) {
    const at = projectWith('export {}\n')
    writeFileSync(join(at, about), '')
    mkdirSync(join(at, 'lib'))
    writeFileSync(join(at, lib), '')
    const server = plugin({}, 'serve', at, { plugins })
    server.development.warnings.mockReturnValue(whole(...project))
    vi.advanceTimersByTime(100)
    return { ...server, at }
  }

  test("it gives the project's warnings where it starts, whatever the page loads", () => {
    const { native, logged } = serving([MARKUP])
    expect(native.serverStart).toHaveBeenCalledWith(
      join(written[0], 'intlify.config.json'),
      'web-app'
    )
    expect(logged).toEqual([`warn [intlify] ${warned([MARKUP])}`])
  })

  test('it says how much is put off where it starts, and again once that changes', () => {
    const { development, update, logged, at } = serving()
    const after = (deferred: string) => {
      development.warnings.mockReturnValue({ ...whole(), deferred })
      update(join(at, 'src/app.ts'))
      vi.advanceTimersByTime(100)
      return logged.splice(0)
    }
    expect(after('Deferred: 2 places in 1 file')).toEqual([
      'info [intlify] Deferred: 2 places in 1 file'
    ])
    expect(after('Deferred: 2 places in 1 file')).toEqual([])
    expect(after('Deferred: 1 place in 1 file')).toEqual([
      'info [intlify] Deferred: 1 place in 1 file'
    ])
    expect(after('')).toEqual(['info [intlify] No place is deferred any more'])
    expect(after('')).toEqual([])
  })

  test('it says so once a page besides index.html changes too', () => {
    const { development, update, logged, at } = serving()
    development.warnings.mockReturnValue({ ...whole(), deferred: 'Deferred: 1 place' })
    update(join(at, about))
    vi.advanceTimersByTime(100)
    expect(logged).toEqual(['info [intlify] Deferred: 1 place'])
  })

  test('what is put off is said after what is new to settle', () => {
    const { development, update, logged, at } = serving()
    development.warnings.mockReturnValue({ ...whole(MARKUP), deferred: 'Deferred: 1 place' })
    update(join(at, 'src/app.ts'))
    vi.advanceTimersByTime(100)
    expect(logged).toEqual([
      `warn [intlify] ${warned([MARKUP])}`,
      'info [intlify] Deferred: 1 place'
    ])
  })

  test('a server started again says how much is put off again', () => {
    const { development, server, hook, logged } = serving()
    development.warnings.mockReturnValue({ ...whole(), deferred: 'Deferred: 1 place' })
    const started = () => {
      hook('configureServer')(server)
      hook('buildStart')()
      vi.advanceTimersByTime(100)
      return logged.splice(0)
    }
    expect(started()).toEqual(['info [intlify] Deferred: 1 place'])
    expect(started()).toEqual(['info [intlify] Deferred: 1 place'])
  })

  test('each environment it starts is no news', () => {
    const { development, hook, logged } = serving([MARKUP])
    hook('buildStart').call(context({ environment: {} }))
    hook('buildStart').call(context({ environment: {} }))
    vi.advanceTimersByTime(100)
    expect(development.warnings).toHaveBeenCalledTimes(2)
    expect(logged).toHaveLength(1)
  })

  test.each(['src/app.ts', '.intlify/registry/current.json', 'intlify.config.json', 'index.html'])(
    'what is new once %s changes is told, and only that',
    file => {
      const { development, update, logged, at } = serving([MARKUP])
      development.warnings.mockReturnValue(whole(MARKUP, INBOX))
      update(join(at, file))
      vi.advanceTimersByTime(99)
      expect(logged).toHaveLength(1)
      vi.advanceTimersByTime(1)
      expect(logged.slice(1)).toEqual([`warn [intlify] ${warnedAgain([INBOX])}`])
    }
  )

  test('what its log left out is told of once something changes, and then no more', () => {
    const { native, hook, update, logged, at } = serving()
    const [first, second] = ['lib/a.ts', 'lib/b.ts'].map(path => kind(UNREAD, `${path}:1:1`))
    native.warningsText.mockImplementationOnce(given => ({ ...worded(given), unsaid: [second] }))
    for (const file of ['lib/a.ts', 'lib/b.ts']) {
      hook('transform')('code', join(at, file))
    }
    const after = () => {
      vi.advanceTimersByTime(100)
      return logged.splice(0)
    }
    const both = kind(UNREAD, ...[first, second].map(({ places: [{ path }] }) => `${path}:1:1`))
    expect(after()).toEqual([`warn [intlify] ${warned([], [both])}`])
    update(join(at, 'src/app.ts'))
    expect(after()).toEqual([`warn [intlify] ${warnedAgain([], [second])}`])
    update(join(at, 'src/app.ts'))
    expect(after()).toEqual([])
  })

  test('a changed index.html is left to Vite, which has it loaded again', () => {
    const { update, sent, at } = serving()
    expect(update(join(at, 'index.html'))).toBeUndefined()
    vi.advanceTimersByTime(100)
    expect(sent).toEqual([])
  })

  test('a file the project is not made from is no reason to look again', () => {
    const { development, update, at } = serving()
    update(join(at, 'README.md'))
    vi.advanceTimersByTime(100)
    expect(development.warnings).toHaveBeenCalledOnce()
  })

  test('the modules a page loads are told of together, once each', () => {
    const { development, hook, logged, at } = serving()
    const load = (file: string) => hook('transform')('code', join(at, file))
    load('lib/a.ts')
    vi.advanceTimersByTime(60)
    load('lib/b.ts')
    vi.advanceTimersByTime(99)
    expect(logged).toEqual([])
    vi.advanceTimersByTime(1)
    const both = `warn [intlify] ${warned([], [kind(UNREAD, 'lib/a.ts:1:1', 'lib/b.ts:1:1')])}`
    expect(logged).toEqual([both])
    // The page is loaded again, which is no reason to look again.
    load('lib/a.ts')
    vi.advanceTimersByTime(100)
    expect(logged).toEqual([both])
    expect(development.warnings).toHaveBeenCalledTimes(2)
  })

  test('a module that becomes a source unit is told of again once it is none', () => {
    const { made, hook, logged, at } = serving()
    const load = (unit: boolean) => {
      made.transformUnit.mockReturnValue({ unit })
      hook('transform')('code', join(at, 'src/made.ts'))
      vi.advanceTimersByTime(100)
      return logged.splice(0)
    }
    const news = `warn [intlify] ${warned([], [kind(UNREAD, 'src/made.ts:1:1')])}`
    expect(load(false)).toEqual([news])
    expect(load(true)).toEqual([])
    expect(made.outsideWarnings).toHaveBeenLastCalledWith([], [])
    expect(load(false)).toEqual([news])
  })

  test('a source unit read again is no reason to look again', () => {
    const { development, hook, at } = serving()
    hook('transform')('code', join(at, 'src/app.ts'))
    vi.advanceTimersByTime(100)
    expect(development.warnings).toHaveBeenCalledOnce()
  })

  test('another page is told of once for the same text, and again when it changes', () => {
    const { hook, logged, at } = serving()
    const open = (html: string) => {
      hook('transformIndexHtml')(html, { filename: join(at, about) })
      vi.advanceTimersByTime(100)
    }
    open('<h1>About</h1>')
    open('<h1>About</h1>')
    open('<h1>About us</h1>')
    expect(logged).toEqual([
      `warn [intlify] ${warned([], [kind(PAGE_TEXT, 'about.html:1:1  <h1>About</h1>')])}`,
      `warn [intlify] ${warnedAgain([], [kind(PAGE_TEXT, 'about.html:1:1  <h1>About us</h1>')])}`
    ])
  })

  test('a page whose file changed since is told of as that is now, and one that is gone is not', () => {
    const { made, hook, update, logged, at } = serving()
    const page = join(at, about)
    writeFileSync(page, '<h1>About</h1>')
    hook('transformIndexHtml')('<h1>About</h1>', { filename: page })
    const after = () => {
      update(join(at, 'src/app.ts'))
      vi.advanceTimersByTime(100)
      return [made.outsideWarnings.mock.lastCall?.[0], logged.splice(0)]
    }
    const first = `warn [intlify] ${warned([], [kind(PAGE_TEXT, 'about.html:1:1  <h1>About</h1>')])}`
    expect(after()).toEqual([[{ path: about, html: '<h1>About</h1>' }], [first]])
    // As often as it changes.
    for (const text of ['<h1>About us</h1>', '<h1>Our team</h1>']) {
      writeFileSync(page, text)
      const news = kind(PAGE_TEXT, `about.html:1:1  ${text}`)
      expect(after()).toEqual([
        [{ path: about, html: text }],
        [`warn [intlify] ${warnedAgain([], [news])}`]
      ])
    }
    rmSync(page)
    expect(after()).toEqual([[], []])
  })

  test('a page that is made of its file is told of as it was served, until that is gone', () => {
    const { made, hook, update, at } = serving()
    const page = join(at, about)
    // Its file holds `source`, and another plugin makes `html` of that.
    const serve = (source: string, html: string) => {
      writeFileSync(page, source)
      hook('transformIndexHtml')(html, { filename: page })
    }
    const after = () => {
      update(join(at, 'src/app.ts'))
      vi.advanceTimersByTime(100)
      return made.outsideWarnings.mock.lastCall?.[0].map(({ html }) => html)
    }
    serve('<h1><%= title %></h1>', '<h1>About</h1>')
    expect(after()).toEqual(['<h1>About</h1>'])
    writeFileSync(page, '<h1><%= title %>!</h1>')
    expect(after()).toEqual(['<h1>About</h1>'])
    serve('<h1><%= title %>!</h1>', '<h1>About!</h1>')
    expect(after()).toEqual(['<h1>About!</h1>'])
    rmSync(page)
    expect(after()).toEqual([])
  })

  test('whether a page is as its file holds it is known from when it was last served', () => {
    const { made, hook, update, at } = serving()
    const page = join(at, about)
    const html = '<h1>About</h1>'
    const servedOf = (source: string) => {
      writeFileSync(page, source)
      hook('transformIndexHtml')(html, { filename: page })
      update(join(at, 'src/app.ts'))
      vi.advanceTimersByTime(100)
      return made.outsideWarnings.mock.lastCall?.[0]
    }
    // The same page each time, though its file is not.
    for (const source of [html, `<%# Its title. %>${html}`, html]) {
      expect(servedOf(source)).toEqual([{ path: about, html }])
    }
    writeFileSync(page, '<h1>About us</h1>')
    update(join(at, 'src/app.ts'))
    vi.advanceTimersByTime(100)
    expect(made.outsideWarnings).toHaveBeenLastCalledWith(
      [{ path: about, html: '<h1>About us</h1>' }],
      []
    )
  })

  test('a page no file holds is told of as it was served', () => {
    const { made, hook, update, at } = serving()
    rmSync(join(at, 'index.html'), { force: true })
    hook('transformIndexHtml')('<h1>Inbox</h1>', { filename: join(at, 'index.html') })
    for (let asked = 0; asked < 2; asked += 1) {
      update(join(at, 'src/app.ts'))
      vi.advanceTimersByTime(100)
      expect(made.outsideWarnings).toHaveBeenLastCalledWith(
        [{ path: 'index.html', html: '<h1>Inbox</h1>' }],
        []
      )
    }
  })

  test('a module whose file is gone is told of no more, and one no file held is', () => {
    const { made, hook, update, at } = serving()
    for (const file of [lib, 'lib/made.ts']) {
      hook('transform')('code', join(at, file))
    }
    const after = () => {
      update(join(at, 'src/app.ts'))
      vi.advanceTimersByTime(100)
      return made.outsideWarnings.mock.lastCall?.[1].map(({ path }) => path)
    }
    expect(after()).toEqual([lib, 'lib/made.ts'])
    rmSync(join(at, lib))
    expect(after()).toEqual(['lib/made.ts'])
  })

  test('a command that stops at what keeps the project from being built is told of as such', () => {
    const { native, development, update, at } = serving()
    development.warnings.mockReturnValue({ ...whole(MARKUP), whole: false, stopsCommands: true })
    update(join(at, 'src/app.ts'))
    vi.advanceTimersByTime(100)
    expect(native.warningsText).toHaveBeenLastCalledWith(
      telling({ listed: [MARKUP], stopsCommands: true }),
      join(at, 'intlify.config.json'),
      'web-app'
    )
  })

  test('what else the files of what is new hold is given with it', () => {
    const { native, development, update, at } = serving([MARKUP])
    const [{ path, line, column, text }] = MARKUP.places
    const place = `${path}:${line}:${column}  ${text}`
    const both = kind(MARKUP.reason, place, `${path}:90:1  'Another'`)
    development.warnings.mockReturnValue(whole(both, INBOX))
    update(join(at, 'src/app.ts'))
    vi.advanceTimersByTime(100)
    expect(native.warningsText).toHaveBeenLastCalledWith(
      telling({
        listed: [kind(MARKUP.reason, `${path}:90:1  'Another'`), INBOX],
        beside: [both, INBOX],
        news: 2
      }),
      join(at, 'intlify.config.json'),
      'web-app'
    )
  })

  test('a page served again as it was is no reason to look again', () => {
    const { development, hook, at } = serving()
    for (let opened = 0; opened < 2; opened += 1) {
      hook('transformIndexHtml')('<h1>About</h1>', { filename: join(at, about) })
      vi.advanceTimersByTime(100)
    }
    expect(development.warnings).toHaveBeenCalledTimes(2)
  })

  test('an address no file holds is no page of its own', () => {
    const { made, hook, at } = serving()
    hook('transformIndexHtml')('<h1>Inbox</h1>', { filename: join(at, 'inbox/3') })
    vi.advanceTimersByTime(100)
    expect(made.outsideWarnings).toHaveBeenLastCalledWith([], [])
  })

  test('while the project cannot be read, its modules show why, and nothing is told', () => {
    const { development, hook, update, logged, at } = serving()
    development.warnings.mockImplementationOnce(() => {
      throw failure()
    })
    hook('transform')('code', join(at, lib))
    vi.advanceTimersByTime(100)
    expect(logged).toEqual([])
    update(join(at, 'src/app.ts'))
    vi.advanceTimersByTime(100)
    expect(logged).toEqual([`warn [intlify] ${warned([], [kind(UNREAD, 'lib/banner.ts:1:1')])}`])
  })

  test('what only a whole build finds is no news once one can be made again', () => {
    const { development, update, logged, at } = serving([MARKUP, INBOX])
    const after = (project: ProjectWarnings) => {
      development.warnings.mockReturnValue(project)
      update(join(at, 'src/app.ts'))
      vi.advanceTimersByTime(100)
      return logged.splice(0)
    }
    expect(logged.splice(0)).toHaveLength(1)
    // A stop leaves only the project's own to be known.
    expect(after({ ...whole(INBOX), whole: false })).toEqual([])
    expect(after(whole(MARKUP, INBOX))).toEqual([])
    // What a whole build no longer finds is gone.
    expect(after(whole(INBOX))).toEqual([])
    expect(after(whole(MARKUP, INBOX))).toEqual([`warn [intlify] ${warnedAgain([MARKUP])}`])
  })

  test('a script that is excluded no more is a unit, and no longer told of', () => {
    const { native, hook, at, made } = serving()
    const load = () => {
      hook('transform')('code', join(at, 'src/app.test.ts'))
      vi.advanceTimersByTime(100)
    }
    load()
    expect(made.outsideWarnings).toHaveBeenLastCalledWith([], [expect.anything()])
    native.excludedBy.mockReturnValue(null)
    load()
    hook('buildStart')()
    vi.advanceTimersByTime(100)
    expect(made.outsideWarnings).toHaveBeenLastCalledWith([], [])
  })

  test('a script that another pattern excludes now is told of with that pattern', () => {
    const { native, development, hook, at, made } = serving()
    const load = () => {
      hook('transform')('code', join(at, 'src/app.test.ts'))
      vi.advanceTimersByTime(100)
      return made.outsideWarnings.mock.lastCall?.[1]
    }
    expect(load()).toEqual([{ path: 'src/app.test.ts', pattern: '**/*.test.*' }])
    native.excludedBy.mockReturnValue('src/*.test.ts')
    expect(load()).toEqual([{ path: 'src/app.test.ts', pattern: 'src/*.test.ts' }])
    expect(development.warnings).toHaveBeenCalledTimes(3)
    // The same pattern is no reason to look again.
    load()
    expect(development.warnings).toHaveBeenCalledTimes(3)
  })

  test('a server that is closed logs nothing more', () => {
    const { development, hook, update, server, logged, at } = serving()
    development.warnings.mockReturnValue(whole(MARKUP))
    update(join(at, 'src/app.ts'))
    hook('closeBundle').call(context({ environment: server.environments.client }))
    vi.advanceTimersByTime(100)
    expect(logged).toEqual([])
  })

  test('a server that is closed leaves another of the same plugin to log', () => {
    const { development, hook, update, server, logged, at } = serving()
    const other = devServer()
    hook('configureServer')(other.server)
    development.warnings.mockReturnValue(whole(MARKUP))
    update(join(at, 'src/app.ts'))
    hook('closeBundle').call(context({ environment: server.environments.client }))
    vi.advanceTimersByTime(100)
    expect(logged).toEqual([])
    expect(other.logged).toEqual([`warn [intlify] ${warned([MARKUP])}`])
  })

  test('a server started again by the same plugin tells of each again', () => {
    const { hook, server, logged } = serving([MARKUP])
    hook('configureServer')(server)
    hook('buildStart')()
    vi.advanceTimersByTime(100)
    expect(logged).toEqual(Array.from({ length: 2 }, () => `warn [intlify] ${warned([MARKUP])}`))
  })

  test('a test run logs neither the tests nor the pages it serves', () => {
    const { made, development, hook, logged, at } = serving(
      [MARKUP],
      [{}, { name: 'vite:css' }, { name: 'vitest:browser' }]
    )
    hook('transform')('code', join(at, lib))
    hook('transformIndexHtml')('<title>Tests</title>', { filename: join(at, about) })
    vi.advanceTimersByTime(100)
    expect(development.warnings).not.toHaveBeenCalled()
    expect(made.outsideWarnings).not.toHaveBeenCalled()
    expect(logged).toEqual([])
  })

  test('a plugin without a name is run beside this one', () => {
    const { logged } = serving([MARKUP], [{}, { name: 'vite:css' }])
    expect(logged).toHaveLength(1)
  })
})

describe('transformIndexHtml', () => {
  const own = ['index.html', 'pages/about.html']
  const other = ['node_modules/vendor/tester.html', '../elsewhere/tester.html']

  /**
   * What the dev server has a page do.
   *
   * @param hook - What gives a hook of the plugin.
   * @param page - The page's file, below the root.
   * @returns The code of the script it adds, or `undefined` when it adds none.
   */
  function scriptOf(hook: ReturnType<typeof plugin>['hook'], page: string): unknown {
    const tags: unknown = hook('transformIndexHtml')('<h1>Page</h1>', {
      filename: resolve(root, page)
    })
    if (tags === undefined) {
      return undefined
    }
    expect(tags).toEqual([
      {
        tag: 'script',
        attrs: { type: 'module', src: expect.stringMatching(/^\/@id\/virtual:intlify\//u) },
        injectTo: 'head-prepend'
      }
    ])
    const [{ attrs }] = tags as [{ attrs: { src: string } }]
    return hook('load')(hook('resolveId')(attrs.src.slice('/@id/'.length)))
  }

  /**
   * The code of a script that a page is given.
   *
   * @param call - What it does.
   * @returns The code.
   */
  function doing(call: string): string {
    return `import { checkPage, passPage } from "virtual:intlify/page"\n${call}\n`
  }

  test.each(['own', 'other'])(
    'a dev server that bundles a page finds the script of the $0 one by its address',
    page => {
      const { hook } = plugin({}, 'serve')
      const id = `virtual:intlify/page/${page}`
      expect(hook('resolveId')(id)).toBe(`\0${id}`)
      expect(hook('resolveId')(`/@id/${id}`)).toBe(`\0${id}`)
    }
  )

  test("the dev server has each page of the project's checked as its own", () => {
    const { hook } = plugin({}, 'serve')
    // Each time one is served, whether its HTML was read before or not.
    expect([...own, ...own].map(page => scriptOf(hook, page))).toEqual(
      Array.from({ length: 4 }, () => doing('checkPage(true, [], import.meta.hot)'))
    )
  })

  test('the dev server has a page of another program checked as such', () => {
    const { hook } = plugin({}, 'serve')
    expect(other.map(page => scriptOf(hook, page))).toEqual([
      doing('checkPage(false, [], import.meta.hot)'),
      doing('checkPage(false, [], import.meta.hot)')
    ])
  })

  test('a page is given no connection to a dev server that has none', () => {
    const { hook } = plugin({}, 'serve', root, { server: { ws: false, fs: { allow: [] } } })
    expect(scriptOf(hook, own[0])).toBe(doing('checkPage(true, [])'))
    expect(scriptOf(hook, other[0])).toBe(doing('checkPage(false, [])'))
  })

  test('a page is given the connection of its own dev server, whatever another has', () => {
    const { hook } = plugin({}, 'serve')
    const { server } = devServer({ ws: false })
    hook('configureServer')(server)
    expect(scriptOf(hook, own[0])).toBe(doing('checkPage(true, [], import.meta.hot)'))
    const page = context({ environment: server.environments.client })
    expect(hook('load').call(page, '\0virtual:intlify/page/own')).toBe(doing('checkPage(true, [])'))
  })

  test('the check of a page is given what is put off, as it is when the page asks', () => {
    const { development, hook } = plugin({}, 'serve')
    development.deferredTexts.mockReturnValue(['Inbox', `It's "new"`])
    const given = `["Inbox","It's \\"new\\""]`
    expect([own[0], other[0]].map(page => scriptOf(hook, page))).toEqual([
      doing(`checkPage(true, ${given}, import.meta.hot)`),
      doing(`checkPage(false, ${given}, import.meta.hot)`)
    ])
    development.deferredTexts.mockReturnValue([])
    expect(scriptOf(hook, own[0])).toBe(doing('checkPage(true, [], import.meta.hot)'))
  })

  test.each([
    { page: own[0], check: 'own' },
    { page: own[1], check: 'own' },
    { page: other[0], check: 'other' }
  ])('the check of $page is made for each time it loads, on each server', ({ page, check }) => {
    const { development, hook } = plugin({}, 'serve')
    const servers = ['first', 'second'].map(name =>
      devServer({}, [
        ['\0virtual:intlify/page/own', `own of the ${name}`],
        ['\0virtual:intlify/page/other', `other of the ${name}`]
      ])
    )
    for (const { server } of servers) {
      hook('configureServer')(server)
    }
    const invalidated = () => servers.flatMap(server => server.invalidated.splice(0))
    invalidated()
    for (let time = 0; time < 2; time++) {
      // A look finds nothing, as it does while no build can be made.
      scriptOf(hook, page)
      expect(invalidated()).toEqual([`${check} of the first`, `${check} of the second`])
    }
    expect(development.lookAgain).toHaveReturnedWith(false)
  })

  test('with devCheck off, only what a page of another program holds is told apart', () => {
    const { development, hook } = plugin({ devCheck: false }, 'serve')
    expect(own.map(page => scriptOf(hook, page))).toEqual([undefined, undefined])
    expect(other.map(page => scriptOf(hook, page))).toEqual([
      doing('passPage()'),
      doing('passPage()')
    ])
    expect(development.deferredTexts).not.toHaveBeenCalled()
  })

  test.each([true, false, undefined])('a build adds nothing with devCheck: %s', devCheck => {
    const { hook } = plugin({ devCheck }, 'build')
    expect([...own, ...other].map(page => scriptOf(hook, page))).toEqual(Array.from({ length: 4 }))
  })
})

describe('configureServer', () => {
  test('what a page reports is logged, a text once until a source changes', () => {
    const { report, update, logged } = plugin({}, 'serve')
    const both = report('Saved 3 items', 'Hint')
    expect(logged).toEqual([`warn [intlify] ${said(both)}`])
    // The page loads again, with another number and another text.
    report('Saved 4 items', 'Hint', 'Close')
    expect(logged).toEqual([
      `warn [intlify] ${said(both)}`,
      `warn [intlify] ${said({ ...both, texts: [{ ...both.texts[0], text: 'Close' }] })}`
    ])
    report('Close', 'Hint')
    expect(logged).toHaveLength(2)
    update(resolve(root, 'src/app.ts'))
    const left = report('Hint')
    expect(logged.at(-1)).toBe(`warn [intlify] ${said(left)}`)
  })

  test.each(['index.html', 'about/index.html'])(
    'what a page reports is logged again once the HTML of one changes: %s',
    page => {
      const { report, update, logged } = plugin({}, 'serve')
      const left = `warn [intlify] ${said(report('Hint'))}`
      update(resolve(root, page))
      report('Hint')
      expect(logged).toEqual([left, left])
    }
  )

  test('a text of an attribute that a page reports is logged', () => {
    const { send, logged } = plugin({}, 'serve')
    const told: PageReport = {
      page: '/',
      lang: '',
      texts: [{ text: 'Hint', element: 'p', attribute: 'title', isLast: true }]
    }
    send(told)
    expect(logged).toEqual([`warn [intlify] ${said(told)}`])
  })

  const hint = { text: 'Hint', element: 'main > p', attribute: null }
  test.each([
    { name: 'nothing', data: undefined },
    { name: 'null', data: null },
    { name: 'no members', data: {} },
    { name: 'no page', data: { lang: 'ja', texts: [hint] } },
    { name: 'no language', data: { page: '/', texts: [hint] } },
    { name: 'no texts', data: { page: '/', lang: 'ja' } },
    { name: 'texts that are no list', data: { page: '/', lang: 'ja', texts: 'Hint' } },
    { name: 'a text that is null', data: { page: '/', lang: 'ja', texts: [null] } },
    { name: 'one beside another', data: { page: '/', lang: 'ja', texts: [hint, null] } },
    { name: 'a number', data: { page: '/', lang: 'ja', texts: [{ ...hint, text: 1 }] } },
    {
      name: 'a text with no element',
      data: { page: '/', lang: 'ja', texts: [{ ...hint, element: undefined }] }
    },
    {
      name: 'a text that says nothing of an attribute',
      data: { page: '/', lang: 'ja', texts: [{ ...hint, attribute: undefined }] }
    }
  ])('what a page sends that is no report is passed over: $name', ({ data }) => {
    const { report, send, logged } = plugin({}, 'serve')
    send(data)
    expect(logged).toEqual([])
    // Nor is it taken for one that was logged.
    const told = report('Hint')
    expect(logged).toEqual([`warn [intlify] ${said(told)}`])
  })

  test('a change that regenerates nothing has no text said again', () => {
    const { report, update, logged } = plugin({}, 'serve')
    report('Hint')
    update(resolve(root, 'README.md'))
    report('Hint')
    expect(logged).toHaveLength(1)
  })

  test('what Vite logs of the console of a page is not logged twice', () => {
    const { report, server, logged } = plugin({}, 'serve')
    server.config.server.forwardConsole.logLevels = ['error', 'warn']
    report('Hint')
    expect(logged).toEqual([])
  })

  test('what a test runner logs of the console of its pages is not logged twice', () => {
    const { report, logged } = plugin({}, 'serve', root, {
      plugins: [{ name: 'vite:css' }, { name: 'vitest:browser' }]
    })
    report('Hint')
    expect(logged).toEqual([])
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
  test('a unit another environment lowered is not named', () => {
    const { production, hook } = plugin()
    const ssr = context({ environment: {} })
    hook('buildStart').call(ssr)
    hook('transform').call(ssr, 'code', app)
    hook('writeBundle')({ dir: writtenBundle() }, bundle)
    expect(production.releaseManifest.mock.calls[0]?.[0][0]).toMatchObject({ roles: ['catalog'] })
  })

  test('a build writes the Release manifest of the written files that hold its modules and units', () => {
    const { production, hook } = plugin()
    hook('transform')('code', resolve(root, 'src/app.ts'))
    hook('transform')('code', resolve(root, 'src/main.ts'))
    const dir = writtenBundle()
    // What is on disk, not the chunk's code, is what the manifest names.
    writeFileSync(join(dir, 'assets/ja.js'), 'ja, changed after it was made')
    hook('writeBundle').call({}, { dir }, bundle)
    expect(production.releaseManifest).toHaveBeenCalledWith([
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
    const { production, hook } = plugin()
    hook('transform')('code', resolve(root, 'src/app.ts'))
    // The next build reuses the lowered unit without lowering it again.
    hook('buildStart')()
    hook('writeBundle').call({}, { dir: writtenBundle() }, bundle)
    expect(production.releaseManifest.mock.calls[0]?.[0][0]).toMatchObject({
      file: 'assets/index.js',
      roles: ['catalog', 'unit']
    })
  })

  test('a unit lowered again to nothing is no longer named', () => {
    const { made, production, hook } = plugin()
    hook('transform')('code', resolve(root, 'src/app.ts'))
    made.transformUnit.mockReturnValue({ unit: true })
    hook('transform')('code', resolve(root, 'src/app.ts'))
    hook('writeBundle').call({}, { dir: writtenBundle() }, bundle)
    expect(production.releaseManifest.mock.calls[0]?.[0][0]).toMatchObject({
      file: 'assets/index.js',
      roles: ['catalog']
    })
  })

  test('the dev server writes no manifest', () => {
    const { production, hook } = plugin({}, 'serve')
    const dir = writtenBundle()
    hook('writeBundle').call({}, { dir }, bundle)
    expect(production.releaseManifest).not.toHaveBeenCalled()
    expect(readdirSync(dir)).not.toContain('intlify-release.json')
  })

  test('a build that writes to no directory writes no manifest', () => {
    const { production, hook } = plugin()
    hook('writeBundle').call({}, {}, bundle)
    expect(production.releaseManifest).not.toHaveBeenCalled()
  })

  test('a build whose manifest cannot be made shows the failure by its message', () => {
    const { production, hook } = plugin()
    const thrownByBinding = new Error('the Store changed during the build')
    production.releaseManifest.mockImplementation(() => {
      throw thrownByBinding
    })
    const dir = writtenBundle()
    const error = thrown(() => hook('writeBundle').call({}, { dir }, bundle))
    expect(error).toBe(thrownByBinding)
    expect(error.stack).toBe(`Error: ${thrownByBinding.message}\n`)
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
    const { production, hook } = plugin()
    expect(hook('load')('\0virtual:intlify/locale/ja')).toBe('module:ja')
    expect(production.localeModule).toHaveBeenCalledWith('ja')
  })

  test("the dev server loads a locale's module built for development", () => {
    const { native, development, hook } = plugin({}, 'serve')
    hook('load')('\0virtual:intlify/locale/ja')
    expect(native.serverStart).toHaveBeenCalledWith(config, 'web-app')
    expect(development.localeModule).toHaveBeenCalledWith('ja')
  })

  test('another module is left to Vite', () => {
    const { hook } = plugin()
    expect(hook('load')(resolve(root, 'src/app.ts'))).toBeUndefined()
  })

  test('the dev server reports the messages shown as source once for the same list', () => {
    const { hook, logged } = plugin({}, 'serve')
    hook('load')('\0virtual:intlify/locale/ja')
    hook('load')('\0virtual:intlify/locale/ja')
    expect(logged).toEqual(['warn [intlify] 1 message:\n  a in ja'])
  })

  test('the dev server reports a changed list again', () => {
    const { development, hook, logged } = plugin({}, 'serve')
    hook('load')('\0virtual:intlify/locale/ja')
    development.untranslated.mockImplementation(() => '2 messages:\n  a in ja\n  b in ja')
    hook('load')('\0virtual:intlify/locale/ja')
    expect(logged).toEqual([
      'warn [intlify] 1 message:\n  a in ja',
      'warn [intlify] 2 messages:\n  a in ja\n  b in ja'
    ])
  })

  test('a build does not warn when it loads the catalog, as it warns whether it does or not', () => {
    const { made, hook } = plugin()
    made.catalogModule.mockReturnValue({ code: 'catalog', warnings: [MARKUP], fallbacks: '' })
    const build = context()
    const code = hook('load').call(build, '\0virtual:intlify/locales')
    expect(code).toBe('catalog')
    expect(made.catalogModule).toHaveBeenCalledOnce()
    expect(build.said).toEqual([])
  })

  test('the dev server leaves the warnings of the catalog to its log', () => {
    const { made, hook, logged } = plugin({}, 'serve')
    made.catalogModule.mockReturnValue({ code: 'catalog', warnings: [MARKUP], fallbacks: '' })
    hook('load')('\0virtual:intlify/locales')
    expect(logged).toEqual([])
  })

  test('a test run logs what the application it loads warns of, once', () => {
    const { made, hook, logged } = plugin({}, 'serve', root, { plugins: [{ name: 'vitest' }] })
    made.catalogModule.mockReturnValue({ code: 'catalog', warnings: [MARKUP], fallbacks: '' })
    hook('load')('\0virtual:intlify/locales')
    hook('load')('\0virtual:intlify/locales')
    expect(logged).toEqual([`warn [intlify] ${warned([MARKUP])}`])
  })

  test('a build says what falls back to another locale, and warns of nothing for it', () => {
    const { made, hook } = plugin()
    made.catalogModule.mockImplementation(() => ({
      code: 'catalog',
      warnings: [],
      fallbacks: 'fr-CA falls back to fr for 3 messages\n  `intlify status --path .` shows each'
    }))
    const build = context()
    hook('load').call(build, '\0virtual:intlify/locales')
    expect(build.said).toEqual([
      'info fr-CA falls back to fr for 3 messages\n  `intlify status --path .` shows each'
    ])
  })

  test('a build in which nothing falls back says nothing of it', () => {
    const { hook } = plugin()
    const build = context()
    hook('load').call(build, '\0virtual:intlify/locales')
    expect(build.said).toEqual([])
  })

  test('the dev server says what falls back once for the same list, and again when it changes', () => {
    const { made, hook, logged } = plugin({}, 'serve')
    const fallingBack = (fallbacks: string) => {
      made.catalogModule.mockImplementation(() => ({
        code: 'catalog',
        warnings: [],
        fallbacks
      }))
      hook('load')('\0virtual:intlify/locales')
    }
    fallingBack('fr-CA falls back to fr for 2 messages')
    fallingBack('fr-CA falls back to fr for 2 messages')
    fallingBack('fr-CA falls back to fr for 1 message')
    // Nothing falls back any more, which is nothing to say.
    fallingBack('')
    expect(logged).toEqual([
      'info [intlify] fr-CA falls back to fr for 2 messages',
      'info [intlify] fr-CA falls back to fr for 1 message'
    ])
  })

  test('the dev server shows a locale module that failed to build on the declaration', () => {
    const { made, hook } = plugin({}, 'serve')
    made.localeModule.mockImplementation(() => {
      throw failure(declared)
    })
    const error = thrown(() => hook('load')('\0virtual:intlify/locale/ja'))
    expect(error.id).toBe(app)
    expect(error.loc).toEqual({ file: app, line: 23, column: 21 })
  })

  test('the dev server shows a catalog module that failed to build on the declaration', () => {
    const { made, hook } = plugin({}, 'serve')
    made.catalogModule.mockImplementation(() => {
      throw failure(declared)
    })
    const error = thrown(() => hook('load')('\0virtual:intlify/locales'))
    expect(error.id).toBe(app)
    expect(error.loc).toEqual({ file: app, line: 23, column: 21 })
  })
})

describe('shouldTransformCachedModule', () => {
  test.each(['src/app.ts', 'src/app.ts?worker_file&type=module', 'about.html'])(
    'a build of a watch reads %s again',
    id => {
      const { hook } = plugin()
      expect(hook('shouldTransformCachedModule')({ id: `${root}/${id}` })).toBe(true)
    }
  )

  test.each([
    'lib/banner.ts',
    'node_modules/vendor/index.js',
    'src/style.css',
    'src/app.ts?raw',
    '../elsewhere/lib/a.ts'
  ])('whether a build of a watch reads %s again is left to other plugins', id => {
    const { hook } = plugin()
    expect(hook('shouldTransformCachedModule')({ id: `${root}/${id}` })).toBeUndefined()
  })

  test('a module no analysis reads is told of though a build of a watch does not read it again', () => {
    const project = projectWith('export {}\n')
    mkdirSync(join(project, 'lib'))
    writeFileSync(join(project, 'lib/banner.ts'), 'export {}\n')
    symlinkSync(join(project, 'lib'), join(project, 'linked'), 'junction')
    const { hook, made } = plugin({ stopOnWarnings: false }, 'build', project)
    const [banner, other] = ['linked/banner.ts', 'lib/other.ts'].map(path => join(project, path))
    for (const id of [banner, other]) {
      hook('shouldTransformCachedModule')({ id })
    }
    const modules = { [banner]: { renderedLength: 1 } }
    hook('generateBundle').call(
      context({ modules: { [other]: 'export {}' } }),
      {},
      { 'index.js': { type: 'chunk', modules } }
    )
    expect(made.outsideWarnings).toHaveBeenCalledWith(
      [],
      [{ path: 'linked/banner.ts', file: 'lib/banner.ts' }]
    )
  })

  test('a module not read again is told of in its own environment', () => {
    const { hook, made } = plugin({ stopOnWarnings: false })
    const [page, ssr] = [context(), context({ environment: {} })]
    hook('buildStart').call(page)
    hook('buildStart').call(ssr)
    const id = resolve(root, 'lib/banner.ts')
    hook('shouldTransformCachedModule').call(page, { id })
    const bundle = { 'index.js': { type: 'chunk', modules: { [id]: { renderedLength: 1 } } } }
    hook('generateBundle').call(ssr, {}, bundle)
    expect(made.outsideWarnings).not.toHaveBeenCalled()
    hook('generateBundle').call(page, {}, bundle)
    expect(made.outsideWarnings).toHaveBeenCalledOnce()
  })

  test('whether a build of a watch reads a generated module again is left to other plugins', () => {
    const { hook } = plugin()
    const id = '\0virtual:intlify/locales'
    expect(hook('shouldTransformCachedModule')({ id })).toBeUndefined()
  })
})

describe('transform', () => {
  /**
   * What the binding is told of the modules a build bundles that no
   * analysis reads, once it has read those of `ids`.
   *
   * @param project - The project's root.
   * @param ids - The IDs of the modules.
   * @param read - Which paths are source units, of those the plugin takes for one.
   * @returns The modules, none when the binding is not asked.
   */
  function unreadOf(project: string, ids: string[], read = (_path: string) => true) {
    const { hook, made } = plugin({ stopOnWarnings: false }, 'build', project)
    made.transformUnit.mockImplementation(path => ({ unit: read(path) }))
    for (const id of ids) {
      hook('transform')('code', id)
    }
    const modules = Object.fromEntries(ids.map(id => [id, { renderedLength: 1 }]))
    hook('generateBundle')({}, { 'index.js': { type: 'chunk', modules } })
    return made.outsideWarnings.mock.calls[0]?.[1] ?? []
  }

  test('a dependency, a declaration, a module elsewhere and a generated one are not the project’s', () => {
    expect(
      unreadOf(root, [
        resolve(root, 'node_modules/vendor/index.js'),
        resolve(root, 'src/types.d.ts'),
        resolve('/elsewhere/lib/a.ts'),
        '\0virtual:intlify/locales',
        'virtual:routes.ts',
        resolve(root, 'src/style.css')
      ])
    ).toEqual([])
  })

  test('a module in src that no file there holds is one no analysis reads', () => {
    const project = projectWith('export {}\n')
    expect(
      unreadOf(
        project,
        [join(project, 'src/app.ts'), join(project, 'src/made.ts')],
        path => path === 'src/app.ts'
      )
    ).toEqual([{ path: 'src/made.ts' }])
  })

  test('an excluded script under src is no unit, and is told of with the pattern', () => {
    const test = resolve(root, 'src/app.test.ts')
    const { made, hook } = plugin()
    expect(hook('transform')('code', test)).toBeUndefined()
    expect(made.transformUnit).not.toHaveBeenCalled()
    expect(unreadOf(root, [test])).toEqual([{ path: 'src/app.test.ts', pattern: '**/*.test.*' }])
  })

  test('the patterns of a build are those it read, whatever the configuration says since', () => {
    const { native, production, hook } = plugin()
    hook('transform')('code', app)
    expect(production.excludedBy).toHaveBeenCalledWith('src/app.ts')
    expect(native.excludedBy).not.toHaveBeenCalled()
  })

  test('the patterns of the dev server are those the configuration says now', () => {
    const { native, hook } = plugin({}, 'serve')
    hook('transform')('code', app)
    expect(native.excludedBy).toHaveBeenCalledWith(config, 'web-app', 'src/app.ts')
  })

  test('a script shows why the project cannot be read when its patterns cannot be either', () => {
    const { native, made, hook } = plugin({}, 'serve')
    const unreadable = new Error('intlify.config.json is not valid')
    native.excludedBy.mockImplementation(() => {
      throw new Error('the patterns cannot be read')
    })
    made.transformUnit.mockImplementation(() => {
      throw unreadable
    })
    expect(thrown(() => hook('transform')('code', app))).toBe(unreadable)
  })

  test('a module imported by another name than its file’s is told of with that name', () => {
    const project = projectWith('export {}\n')
    symlinkSync(join(project, 'src'), join(project, 'src/again'), 'junction')
    expect(unreadOf(project, [join(project, 'src/again/app.ts')], () => false)).toEqual([
      { path: 'src/again/app.ts', file: 'src/app.ts' }
    ])
  })

  test('the text or the address of a file in src is no module to lower', () => {
    const { made, hook } = plugin()
    for (const query of ['raw', 'url', 'v=1&raw']) {
      expect(hook('transform')('export default "…"', `${app}?${query}`)).toBeUndefined()
    }
    expect(made.transformUnit).not.toHaveBeenCalled()
    expect(unreadOf(root, [`${app}?raw`, `${app}?url`])).toEqual([])
  })

  test('the text or the address of a file elsewhere bundles no module of it', () => {
    const banner = resolve(root, 'lib/banner.ts')
    expect(unreadOf(root, [`${banner}?raw`, `${banner}?url`, `${banner}?v=1&raw`])).toEqual([])
    // A query that only looks like one of them bundles the module.
    for (const query of ['rawest', 'curl']) {
      expect(unreadOf(root, [`${banner}?${query}`])).toEqual([{ path: 'lib/banner.ts' }])
    }
  })

  test('what starts a worker of a unit is not the unit, whose own build lowers it', () => {
    const { made, hook } = plugin()
    for (const query of ['worker', 'sharedworker', 'worker&url', 'worker&inline']) {
      expect(hook('transform')('', `${app}?${query}`)).toBeUndefined()
    }
    expect(made.transformUnit).not.toHaveBeenCalled()
    expect(unreadOf(root, [`${app}?worker`, `${app}?sharedworker&url`])).toEqual([])
  })

  test('the module of a worker is lowered', () => {
    const { hook } = plugin()
    expect(hook('transform')('code', `${app}?worker_file&type=module`)).toMatchObject({
      code: 'lowered:code'
    })
  })

  test('a worker of a file no analysis reads is told of by its file', () => {
    const count = resolve(root, 'lib/count.ts')
    expect(unreadOf(root, [`${count}?worker`])).toEqual([{ path: 'lib/count.ts' }])
    expect(unreadOf(root, [`${count}?worker&url`])).toEqual([{ path: 'lib/count.ts' }])
  })

  test('a source unit is lowered', () => {
    const { made, hook } = plugin()
    expect(hook('transform')('code', resolve(root, 'src/app.ts'))).toEqual({
      code: 'lowered:code',
      map: null
    })
    expect(made.transformUnit).toHaveBeenCalledWith('src/app.ts', 'code')
  })

  test.each([
    { query: '?worker_file&type=classic', as: 'script' },
    { query: '?v=1&worker_file&type=classic&t=2', as: 'script' },
    { query: '?worker_file&type=module', as: 'lowered' },
    { query: '?type=classic', as: 'lowered' },
    { query: '', as: 'lowered' }
  ])('the dev server lowers a unit it serves with $query as a $as', ({ query, as }) => {
    const { development, hook } = plugin({}, 'serve')
    expect(hook('transform')('code', `${resolve(root, 'src/app.ts')}${query}`)).toEqual({
      code: `${as}:code`,
      map: null
    })
    expect(development.transformScript.mock.calls).toEqual(
      as === 'script' ? [['src/app.ts', 'code']] : []
    )
  })

  test('a build lowers the worker of a page as any unit, since it bundles it', () => {
    const { hook } = plugin()
    const id = `${resolve(root, 'src/app.ts')}?worker_file&type=classic`
    expect(hook('transform')('code', id)).toEqual({ code: 'lowered:code', map: null })
  })

  test('a source unit the binding leaves as it is is not transformed', () => {
    const { made, hook } = plugin()
    expect(hook('transform')('code', resolve(root, 'src/main.ts'))).toBeUndefined()
    expect(made.transformUnit).toHaveBeenCalledTimes(1)
  })

  test('a module that is no source unit is not given to the binding', () => {
    const { made, hook } = plugin()
    expect(hook('transform')('code', resolve(root, 'node_modules/x/index.js'))).toBeUndefined()
    expect(made.transformUnit).not.toHaveBeenCalled()
  })

  test('the dev server shows a unit that failed to build on the declaration the failure names', () => {
    const { made, hook } = plugin({}, 'serve')
    made.transformUnit.mockImplementation(() => {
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
    const { made, hook } = plugin({}, 'serve', project)
    made.transformUnit.mockImplementation(() => {
      throw failure({ path: 'src/app.ts', line: 2, column: 40 })
    })
    const error = thrown(() => hook('transform')('code', join(project, 'src/main.ts')))
    expect(error.loc).toEqual({ file: join(project, 'src/app.ts'), line: 2, column: 40 })
  })

  test('the dev server still shows a failure whose line the file no longer has', () => {
    // The file changed after the build read it.
    const project = projectWith('export {}\n')
    const { made, hook } = plugin({}, 'serve', project)
    const placed = failure(declared)
    made.transformUnit.mockImplementation(() => {
      throw placed
    })
    const error = thrown(() => hook('transform')('code', join(project, 'src/main.ts')))
    expect(error).toBe(placed)
    expect(error.id).toBe(join(project, 'src/app.ts'))
  })

  test('the dev server leaves a failure that names no declaration as it is', () => {
    const { made, hook } = plugin({}, 'serve')
    const unplaced = failure()
    made.transformUnit.mockImplementation(() => {
      throw unplaced
    })
    const error = thrown(() => hook('transform')('code', resolve(root, 'src/main.ts')))
    expect(error).toBe(unplaced)
    expect(error.id).toBeUndefined()
    expect(error.loc).toBeUndefined()
  })

  test('the dev server leaves a thrown value other than an error as it is', () => {
    const { made, hook } = plugin({}, 'serve')
    // Only an error of the binding is placed, whatever a value carries.
    const value = { place: declared }
    made.transformUnit.mockImplementation(() => {
      throw value
    })
    const error = thrown(() => hook('transform')('code', resolve(root, 'src/main.ts')))
    expect(error).toBe(value)
    expect(error.id).toBeUndefined()
    expect(error.loc).toBeUndefined()
  })

  test('a build shows a failure by its message, without the frames that threw it', () => {
    const { made, hook } = plugin()
    const thrownByBinding = failure(declared)
    made.transformUnit.mockImplementation(() => {
      throw thrownByBinding
    })
    const error = thrown(() => hook('transform')('code', resolve(root, 'src/main.ts')))
    expect(error).toBe(thrownByBinding)
    expect(error.stack).toBe(`Error: ${thrownByBinding.message}\n`)
    expect(error.id).toBeUndefined()
    expect(error.loc).toBeUndefined()
  })

  test('a build leaves a thrown value other than an error as it is', () => {
    const { made, hook } = plugin()
    const value = { place: declared }
    made.transformUnit.mockImplementation(() => {
      throw value
    })
    expect(thrown(() => hook('transform')('code', resolve(root, 'src/main.ts')))).toBe(value)
    expect(value).not.toHaveProperty('stack')
  })
})

describe('what the dev server serves from', () => {
  beforeEach(() => {
    vi.useFakeTimers()
  })

  /** The modules the server made of the project. */
  const all = ['catalog-module', 'ja-module', 'app-module']
  /** Those that another one, {@link devServer}, made of it. */
  const others = [...all, 'ja-module at the edge', 'edge-module']
  /** What has the open pages of a server loaded again. */
  const reload = { type: 'full-reload' }

  /**
   * A dev server that made a module, and so has something to serve from.
   *
   * @param options - The options of the plugin.
   * @param plugins - The other plugins of the server.
   * @param connection - What the server is told of its connection to the pages.
   * @returns The server, as {@link plugin} gives it.
   */
  function serving(
    options: Parameters<typeof plugin>[0] = {},
    plugins: readonly { name?: string }[] = [],
    connection: { ws?: false; hmr?: false } = {}
  ) {
    const server = plugin(options, 'serve', root, {
      plugins,
      server: { ...connection, fs: { allow: [] } }
    })
    server.hook('transform')('code', app)
    return server
  }

  test('one build makes every module, and what the server logs', () => {
    const { native, development, hook } = serving()
    hook('transform')('code', resolve(root, 'src/main.ts'))
    hook('transform')('code', `${app}?worker_file&type=classic`)
    hook('load')('\0virtual:intlify/locales')
    hook('load')('\0virtual:intlify/locale/ja')
    vi.advanceTimersByTime(100)
    expect(development.warnings).toHaveBeenCalledOnce()
    expect(native.serverStart).toHaveBeenCalledOnce()
    expect(development.changed).not.toHaveBeenCalled()
  })

  test('the environments share it', () => {
    const { native, hook } = serving()
    hook('transform').call(context({ environment: {} }), 'code', app)
    expect(native.serverStart).toHaveBeenCalledOnce()
  })

  test('a server started again by the same plugin serves from another', () => {
    const { native, hook, server } = serving()
    hook('configureServer')(server)
    hook('transform')('code', app)
    expect(native.serverStart).toHaveBeenCalledTimes(2)
  })

  test.each([
    'src/app.ts',
    'src/new.ts',
    '.intlify/store/ja.json',
    '.intlify/registry/current.json',
    'intlify.config.json',
    'index.html'
  ])('a change to %s has the next module made from the project as it is then', file => {
    const { development, update } = serving()
    update(resolve(root, file))
    expect(development.changed).toHaveBeenCalledOnce()
  })

  test.each(['README.md', 'about.html', 'src/app.test.ts', 'src/style.css', 'lib/banner.ts'])(
    'a change to %s leaves it as it is',
    file => {
      const { development, update } = serving()
      update(resolve(root, file))
      expect(development.changed).not.toHaveBeenCalled()
    }
  )

  test('a change is told once, whichever environments hear of it', () => {
    const { development, update } = serving()
    update(resolve(root, 'src/app.ts'))
    update(resolve(root, 'src/app.ts'), 'update', 'ssr')
    expect(development.changed).toHaveBeenCalledOnce()
  })

  test('a server started by the same plugin has what an open one made made again', () => {
    const { hook, invalidated } = serving()
    const other = devServer()
    hook('configureServer')(other.server)
    expect(invalidated).toEqual(all)
    expect(other.invalidated).toEqual([])
  })

  test('a change has each open server make its modules again, and load its pages again', () => {
    const { hook, update, invalidated, sent } = serving()
    const other = devServer()
    hook('configureServer')(other.server)
    invalidated.splice(0)
    update(app)
    expect(invalidated).toEqual(all)
    expect(other.invalidated).toEqual(others)
    vi.advanceTimersByTime(100)
    expect(sent).toEqual([reload])
    expect(other.sent).toEqual([reload])
  })

  test('a change reaches no server that is closed', () => {
    const { hook, update, server, invalidated, sent } = serving()
    const other = devServer()
    hook('configureServer')(other.server)
    invalidated.splice(0)
    hook('closeBundle').call(context({ environment: server.environments.client }))
    update(app)
    vi.advanceTimersByTime(100)
    expect(invalidated).toEqual([])
    expect(sent).toEqual([])
    expect(other.invalidated).toEqual(others)
    expect(other.sent).toEqual([reload])
  })

  test.each([
    ['when what closes is of none', 'closeBundle', {}],
    // Where Vite bundles the pages.
    ['at the end of a bundle of its pages', 'buildEnd', undefined]
  ] as const)('a change still reaches a server %s', (_name, ends, environment) => {
    const { hook, update, server, invalidated, sent } = serving()
    invalidated.splice(0)
    hook(ends).call(context({ environment: environment ?? server.environments.client }))
    update(app)
    vi.advanceTimersByTime(100)
    expect(invalidated).toEqual(all)
    expect(sent).toEqual([reload])
  })

  test.each(['src/app.ts', '.intlify/store/ja.json', 'intlify.config.json', 'index.html'])(
    'a test runner has every module made again after a change to %s',
    file => {
      const { development, hook, invalidated, sent } = serving({}, [{ name: 'vitest' }])
      hook('watchChange')(resolve(root, file), { event: 'update' })
      expect(development.changed).toHaveBeenCalledOnce()
      expect(invalidated).toEqual(all)
      vi.advanceTimersByTime(100)
      expect(sent).toEqual([])
    }
  )

  test.each(['README.md', 'src/app.test.ts'])(
    'a test runner keeps them as they are after a change to %s',
    file => {
      const { development, hook, invalidated } = serving({}, [{ name: 'vitest' }])
      hook('watchChange')(resolve(root, file), { event: 'update' })
      expect(development.changed).not.toHaveBeenCalled()
      expect(invalidated).toEqual([])
    }
  )

  describe.each([{ hmr: false }, { ws: false }] as const)(
    'on a server that can have no page loaded again, as with %o',
    connection => {
      test.each(['\0virtual:intlify/locales', '\0virtual:intlify/locale/ja'])(
        'an open page is given %s of the project as it was',
        id => {
          const { development, hook, invalidated } = serving({}, [], connection)
          hook('watchChange')(app, { event: 'update' })
          hook('load')(id)
          expect(development.changed).not.toHaveBeenCalled()
          expect(development.lookAgain).not.toHaveBeenCalled()
          expect(invalidated).toEqual([])
        }
      )

      test('an open page goes on with the project as it was, though a change is told', () => {
        const { development, update, invalidated, sent } = serving({}, [], connection)
        expect(update(app)).toEqual([])
        vi.advanceTimersByTime(100)
        expect(development.changed).not.toHaveBeenCalled()
        expect(invalidated).toEqual([])
        expect(sent).toEqual([])
      })

      test('a change has the pages of another server loaded again', () => {
        const { hook, update, invalidated, sent } = serving()
        hook('configureServer')(devServer(connection).server)
        invalidated.splice(0)
        update(app)
        vi.advanceTimersByTime(100)
        expect(invalidated).toEqual(all)
        expect(sent).toEqual([reload])
      })

      test('a change is told to none of its pages, though another server could', () => {
        const { hook, update, invalidated, sent } = serving({}, [], connection)
        hook('configureServer')(devServer().server)
        invalidated.splice(0)
        expect(update(app)).toEqual([])
        vi.advanceTimersByTime(100)
        expect(invalidated).toEqual([])
        expect(sent).toEqual([])
      })

      test('an open page of another server is given the project as it is', () => {
        const { development, hook } = serving()
        const { server } = devServer(connection)
        hook('configureServer')(server)
        const page = context({ environment: server.environments.client })
        hook('load').call(page, '\0virtual:intlify/locale/ja')
        expect(development.lookAgain).not.toHaveBeenCalled()
        hook('load')('\0virtual:intlify/locale/ja')
        expect(development.lookAgain).toHaveBeenCalledOnce()
      })

      test.each([
        ['that names no environment', {}],
        ['for an environment of none', context({ environment: {} })]
      ])('a call %s goes by the server started last', (_name, call) => {
        const { development, hook } = serving()
        hook('configureServer')(devServer(connection).server)
        development.lookAgain.mockClear()
        hook('load').call(call, '\0virtual:intlify/locale/ja')
        expect(development.lookAgain).not.toHaveBeenCalled()
      })

      test('an open page is given the project as it was, though its server closes', () => {
        const { development, hook } = serving()
        const { server } = devServer(connection)
        hook('configureServer')(server)
        const page = context({ environment: server.environments.client })
        hook('configureServer')(devServer().server)
        hook('closeBundle').call(page)
        development.lookAgain.mockClear()
        hook('load').call(page, '\0virtual:intlify/locale/ja')
        expect(development.lookAgain).not.toHaveBeenCalled()
      })

      test('a page that loads is given the project as it is', () => {
        const { development, hook, invalidated } = serving({}, [], connection)
        development.lookAgain.mockReturnValueOnce(true)
        hook('transformIndexHtml')('', { filename: resolve(root, 'index.html') })
        expect(invalidated).toEqual(all)
      })

      test('a unit is lowered from code the build did not read as the project is', () => {
        const { development, hook, invalidated } = serving({}, [], connection)
        development.holds.mockReturnValueOnce(false)
        development.lookAgain.mockReturnValueOnce(true)
        hook('transform')('edited', app)
        expect(invalidated).toEqual(all)
      })

      test('a test runner is given it as it is', () => {
        const { development, hook, invalidated } = serving({}, [{ name: 'vitest' }], connection)
        development.lookAgain.mockReturnValueOnce(true)
        hook('load')('\0virtual:intlify/locale/ja')
        expect(invalidated).toEqual(all)
      })
    }
  )

  test('a build of a watch begins again by itself', () => {
    const { hook, invalidated } = plugin()
    hook('watchChange')(app, { event: 'update' })
    expect(invalidated).toEqual([])
  })

  test('a server that can tell its pages nothing updates the registry all the same', () => {
    const { native, development, update } = serving({ devUpdates: true }, [], { ws: false })
    update(app)
    expect(native.devUpdate).toHaveBeenCalledOnce()
    expect(development.changed).not.toHaveBeenCalled()
  })

  test('the registry is updated before the next module is made', () => {
    const { native, development, update } = serving({ devUpdates: true })
    update(resolve(root, 'src/app.ts'))
    const [updated] = native.devUpdate.mock.invocationCallOrder
    const [changed] = development.changed.mock.invocationCallOrder
    expect(updated).toBeLessThan(changed)
  })

  test('a page that loads has the files looked at', () => {
    const { development, hook } = serving()
    for (const page of ['index.html', 'about.html']) {
      hook('transformIndexHtml')('', { filename: resolve(root, page) })
    }
    expect(development.lookAgain).toHaveBeenCalledTimes(2)
  })

  test('a page that loads after a change no one told of has every module made again', () => {
    const { development, hook, invalidated } = serving()
    vi.advanceTimersByTime(100)
    hook('transformIndexHtml')('', { filename: resolve(root, 'other/index.html') })
    expect(invalidated).toEqual([])
    development.lookAgain.mockReturnValueOnce(true)
    hook('transformIndexHtml')('', { filename: resolve(root, 'other/index.html') })
    expect(invalidated).toEqual(all)
    // What there is to say is said anew.
    expect(development.warnings).toHaveBeenCalledOnce()
    vi.advanceTimersByTime(100)
    expect(development.warnings).toHaveBeenCalledTimes(2)
  })

  test('it has no open page loaded again, as it may take the place of one', () => {
    const { development, hook, sent } = serving()
    development.lookAgain.mockReturnValueOnce(true)
    hook('transformIndexHtml')('', { filename: resolve(root, 'index.html') })
    vi.advanceTimersByTime(100)
    expect(sent).toEqual([])
  })

  test.each([
    ['the catalog', '\0virtual:intlify/locales', 'catalogModule'],
    ['a locale module', '\0virtual:intlify/locale/ja', 'localeModule']
  ] as const)('the files are looked at before %s is made', (_, id, name) => {
    const { development, hook, invalidated, sent } = serving()
    hook('load')(id)
    const [looked] = development.lookAgain.mock.invocationCallOrder
    const [made] = development[name].mock.invocationCallOrder
    expect(looked).toBeLessThan(made)
    vi.advanceTimersByTime(100)
    expect(invalidated).toEqual([])
    expect(sent).toEqual([])
  })

  test.each(['\0virtual:intlify/locales', '\0virtual:intlify/locale/ja'])(
    'an open page that asks for %s after a change no one told of is loaded again',
    id => {
      const { development, hook, invalidated, sent } = serving()
      development.lookAgain.mockReturnValueOnce(true)
      expect(hook('load')(id)).toEqual(expect.any(String))
      expect(invalidated).toEqual(all)
      // The page that asks may load still, and be told of nothing yet.
      expect(sent).toEqual([])
      vi.advanceTimersByTime(100)
      expect(sent).toEqual([reload])
    }
  )

  test.each([app, `${app}?worker_file&type=classic`])(
    'the files are looked at before %s is lowered from code the build did not read',
    id => {
      const { development, hook, invalidated, sent } = serving()
      hook('transform')('code', id)
      expect(development.holds).toHaveBeenLastCalledWith('src/app.ts', 'code')
      expect(development.lookAgain).not.toHaveBeenCalled()
      development.holds.mockReturnValueOnce(false)
      development.lookAgain.mockReturnValueOnce(true)
      hook('transform')('edited', id)
      const [looked] = development.lookAgain.mock.invocationCallOrder
      const lower = id === app ? development.transformUnit : development.transformScript
      expect(looked).toBeLessThan(lower.mock.invocationCallOrder.at(-1) ?? 0)
      expect(lower).toHaveBeenLastCalledWith('src/app.ts', 'edited')
      expect(invalidated).toEqual(all)
      vi.advanceTimersByTime(100)
      expect(sent).toEqual([reload])
    }
  )

  test('a test runner loads what it needs by itself', () => {
    const { development, hook, invalidated, sent } = serving({}, [{ name: 'vitest' }])
    development.lookAgain.mockReturnValueOnce(true)
    hook('load')('\0virtual:intlify/locale/ja')
    expect(invalidated).toEqual(all)
    vi.advanceTimersByTime(100)
    expect(sent).toEqual([])
  })

  test('a page that loads before any module has nothing to look at', () => {
    const { native, development, hook, update } = plugin({}, 'serve')
    hook('transformIndexHtml')('', { filename: resolve(root, 'index.html') })
    update(resolve(root, 'src/app.ts'))
    expect(development.lookAgain).not.toHaveBeenCalled()
    expect(development.changed).not.toHaveBeenCalled()
    expect(native.serverStart).not.toHaveBeenCalled()
  })

  test('a page of a build looks at no file', () => {
    const { native, development, hook } = plugin()
    hook('transform')('code', app)
    hook('transformIndexHtml')('', { filename: resolve(root, 'index.html') })
    expect(native.serverStart).not.toHaveBeenCalled()
    expect(development.lookAgain).not.toHaveBeenCalled()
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

  test('an excluded script under src is left alone, and updates no registry', () => {
    const { native, update, invalidated, sent } = plugin({ devUpdates: true }, 'serve')
    expect(update(resolve(root, 'src/app.test.ts'))).toBeUndefined()
    expect(invalidated).toEqual([])
    expect(native.devUpdate).not.toHaveBeenCalled()
    vi.advanceTimersByTime(100)
    expect(sent).toEqual([])
  })

  test('a changed page is left to Vite, and its check is given what is put off of it now', () => {
    const { update, invalidated, sent } = plugin()
    expect(update(resolve(root, 'about.html'))).toBeUndefined()
    expect(invalidated).toEqual(['catalog-module', 'ja-module', 'app-module'])
    vi.advanceTimersByTime(100)
    expect(sent).toEqual([])
  })

  test('another file is left alone', () => {
    const { update, invalidated, sent } = plugin()
    expect(update(resolve(root, 'README.md'))).toBeUndefined()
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

  test('an update refused for the same reason is reported once, until one is made', () => {
    const { native, update, logged } = plugin({ devUpdates: true }, 'serve')
    const refuse = (reason: string) => {
      native.devUpdate.mockImplementation(() => {
        throw new Error(reason)
      })
      // A tool that writes several files at once has an update made for each.
      for (const file of ['src/a.ts', 'src/b.ts', 'src/c.ts']) {
        update(resolve(root, file))
      }
      return logged.splice(0)
    }
    const refused = (reason: string) =>
      `warn [intlify] the identity registry was not updated:\n${reason}`
    expect(refuse('one')).toEqual([refused('one')])
    expect(refuse('two')).toEqual([refused('two')])
    native.devUpdate.mockImplementation(() => '')
    update(resolve(root, 'src/a.ts'))
    expect(logged).toEqual([])
    expect(refuse('two')).toEqual([refused('two')])
  })

  test('a server started again reports a refused update again', () => {
    const { native, hook, server, update, logged } = plugin({ devUpdates: true }, 'serve')
    native.devUpdate.mockImplementation(() => {
      throw new Error('one')
    })
    update(resolve(root, 'src/app.ts'))
    hook('configureServer')(server)
    update(resolve(root, 'src/app.ts'))
    expect(logged).toHaveLength(2)
  })
})

describe('configureVitest', () => {
  type Named = 'defineCacheKeyGenerator' | 'experimental_defineCacheKeyGenerator'

  /**
   * What Vitest is told to keep the module `id` by.
   *
   * @param id - The module's ID.
   * @param name - What the version of Vitest calls what it is told with.
   * @returns `false` to keep nothing of the module, or `undefined` to go by its own code.
   */
  function keyOf(id: string, name: Named = 'defineCacheKeyGenerator'): unknown {
    return watching(name).keyOf({ id })
  }

  /**
   * A run of Vitest that goes on.
   *
   * @param name - What the version of Vitest calls what it is told with.
   * @returns What it is told to keep a module by, each file it was told to forget, and a change.
   */
  function watching(name: Named = 'defineCacheKeyGenerator') {
    const define = vi.fn<(keyOf: (module: { id: string }) => unknown) => void>()
    const forgotten: string[] = []
    const vitest = { invalidateFile: (file: string) => forgotten.push(file) }
    const plugins = [{ name: 'vitest' }]
    const { hook, native } = plugin({}, 'serve', root, { plugins })
    hook('configureVitest')({ vitest, [name]: define })
    expect(define).toHaveBeenCalledOnce()
    const changed = () => hook('watchChange')(config, { event: 'update' })
    return { keyOf: define.mock.calls[0][0], forgotten, native, changed }
  }

  test.each([
    ['a unit', app],
    ['a unit asked for by a query', `${app}?v=1`],
    ['the catalog', '\0virtual:intlify/locales'],
    ['the module of a locale', '\0virtual:intlify/locale/ja']
  ])('%s is not kept, as it follows from the whole project', (_name, id) => {
    expect(keyOf(id)).toBe(false)
  })

  test.each([
    ['a test', resolve(root, 'tests/app.ts')],
    ['a test beside the code, which a pattern excludes', resolve(root, 'src/app.test.ts')],
    ['the runtime', resolve(root, 'node_modules/intlify/dist/runtime.js')],
    ['what another plugin generates', '\0virtual:other']
  ])('%s is kept by its own code', (_name, id) => {
    expect(keyOf(id)).toBeUndefined()
  })

  test('a script the patterns take in is forgotten, by its file', () => {
    const { keyOf, forgotten, native, changed } = watching()
    const [one, other] = ['src/app.test.ts', 'src/other.test.ts'].map(path => resolve(root, path))
    keyOf({ id: one })
    keyOf({ id: `${one}?v=1` })
    keyOf({ id: other })
    native.excludedBy.mockImplementation((_config, _profile, path) =>
      path === 'src/app.test.ts' ? null : 'src/other.test.ts'
    )
    changed()
    expect(forgotten).toEqual([one])
    // It is asked for anew, and told apart from then on.
    expect(keyOf({ id: one })).toBe(false)
    changed()
    expect(forgotten).toEqual([one])
  })

  test('a script the patterns still exclude is kept, whatever changed', () => {
    const { keyOf, forgotten, changed } = watching()
    keyOf({ id: resolve(root, 'src/app.test.ts') })
    changed()
    expect(forgotten).toEqual([])
  })

  test('an earlier version is told by the name it knows', () => {
    expect(keyOf(app, 'experimental_defineCacheKeyGenerator')).toBe(false)
  })

  test('a version that knows both names is told by the later alone', () => {
    const [now, before] = [vi.fn<() => void>(), vi.fn<() => void>()]
    plugin({}, 'serve').hook('configureVitest')({
      defineCacheKeyGenerator: now,
      experimental_defineCacheKeyGenerator: before
    })
    expect(now).toHaveBeenCalledOnce()
    expect(before).not.toHaveBeenCalled()
  })

  test('a version that keeps no module is told nothing', () => {
    expect(() => plugin({}, 'serve').hook('configureVitest')({})).not.toThrow()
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

describe('fileOf', () => {
  test('an id that is a path names that file, without its query', () => {
    expect(fileOf(`${app}?v=1&t=2`)).toBe(app)
  })

  test('an id that is no path names no file', () => {
    for (const id of [
      'virtual:routes.ts',
      '~build/meta.js',
      '#routes.ts',
      '\0/project/src/app.ts'
    ]) {
      expect(fileOf(id)).toBeUndefined()
    }
  })
})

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

describe('forwardsWarnings', () => {
  test.each([
    { levels: ['error', 'warn'], forwards: true },
    { levels: ['error'], forwards: false },
    { levels: [], forwards: false }
  ])(
    'a server that logs $levels of a console logs its warnings: $forwards',
    ({ levels, forwards }) => {
      const { server } = devServer()
      const forwarding = {
        ...server,
        config: { ...server.config, server: { forwardConsole: { logLevels: levels } } }
      }
      expect(forwardsWarnings(forwarding)).toBe(forwards)
    }
  )

  test('a server of a Vite that logs no console logs none', () => {
    const { server } = devServer()
    expect(forwardsWarnings(server)).toBe(false)
    const without = { ...server, config: { ...server.config, server: {} } }
    expect(forwardsWarnings(without)).toBe(false)
  })
})

describe('isOutside', () => {
  test('a file above the project, or on another drive, is outside it', () => {
    for (const path of ['..', '../lib/a.ts', 'D:/lib/a.ts', 'd:/lib/a.ts']) {
      expect(isOutside(path)).toBe(true)
    }
  })

  test("a dependency's file is not the project's own", () => {
    expect(isOutside('node_modules/vendor/index.js')).toBe(true)
    expect(isOutside('packages/app/node_modules/vendor/index.js')).toBe(true)
  })

  test('a file in the project is its own', () => {
    for (const path of ['index.html', 'src/app.ts', '..notes/a.ts', 'lib/node_modules.ts']) {
      expect(isOutside(path)).toBe(false)
    }
  })
})

describe('unreadPath', () => {
  test('a script outside src is bundled and not read', () => {
    expect(unreadPath(config, resolve(root, 'lib/banner.ts'))).toBe('lib/banner.ts')
  })

  test('the query of a module id is not part of the path', () => {
    expect(unreadPath(config, `${resolve(root, 'lib/banner.ts')}?v=1`)).toBe('lib/banner.ts')
  })

  test('a script at the project root is bundled and not read', () => {
    expect(unreadPath(config, resolve(root, 'main.ts'))).toBe('main.ts')
  })

  test('a script under src of a kind no analysis reads is bundled and not read', () => {
    for (const path of ['src/app.tsx', 'src/app.jsx', 'src/app.cts', 'src/app.cjs']) {
      expect(unreadPath(config, resolve(root, path))).toBe(path)
    }
  })

  test('a script whose extension is in capitals is bundled and not read', () => {
    for (const path of ['src/app.TS', 'lib/banner.Js']) {
      expect(unreadPath(config, resolve(root, path))).toBe(path)
    }
    expect(unreadPath(config, resolve(root, 'lib/types.D.TS'))).toBeUndefined()
  })

  test('a script in a hidden directory under src is bundled and not read', () => {
    expect(unreadPath(config, resolve(root, 'src/.generated/app.ts'))).toBe('src/.generated/app.ts')
  })

  test('a source unit is read', () => {
    expect(unreadPath(config, `${resolve(root, 'src/app.ts')}?v=1`)).toBeUndefined()
  })

  test("a dependency is not the project's", () => {
    expect(unreadPath(config, resolve(root, 'node_modules/vendor/index.js'))).toBeUndefined()
  })

  test('a module outside the project is not read as one of its own', () => {
    expect(unreadPath(config, resolve('/elsewhere/lib/a.ts'))).toBeUndefined()
  })

  test('a declaration file and a file other than a script hold no text to read', () => {
    expect(unreadPath(config, resolve(root, 'lib/types.d.ts'))).toBeUndefined()
    expect(unreadPath(config, resolve(root, 'lib/style.css'))).toBeUndefined()
  })

  test('a module a plugin generates is not a file', () => {
    expect(unreadPath(config, '\0virtual:intlify/locales')).toBeUndefined()
    // Where Vite runs in the project, as it does, such an id would read as
    // a path below the root.
    const here = configPath(process.cwd(), undefined)
    for (const id of ['\0plugin/generated.ts', 'virtual:routes.ts', '#routes.ts']) {
      expect(unreadPath(here, id)).toBeUndefined()
      expect(unitPath(here, `src/${id}`)).toBeUndefined()
    }
  })
})

describe('ownPath', () => {
  test('a file imported by its own name has no other', () => {
    const project = projectWith('export {}\n')
    expect(ownPath(join(project, 'intlify.config.json'), 'src/app.ts')).toBeUndefined()
  })

  test('a file imported through a link of the project is named by where it is', () => {
    const project = projectWith('export {}\n')
    symlinkSync(join(project, 'src'), join(project, 'lib'), 'junction')
    expect(ownPath(join(project, 'intlify.config.json'), 'lib/app.ts')).toBe('src/app.ts')
  })

  test('a project reached through a link is still the project', () => {
    const project = projectWith('export {}\n')
    const link = join(mkdtempSync(join(tmpdir(), 'intlify-link-')), 'app')
    written.push(resolve(link, '..'))
    symlinkSync(project, link, 'junction')
    expect(ownPath(join(link, 'intlify.config.json'), 'src/app.ts')).toBeUndefined()
  })

  test('a file outside the project is not named', () => {
    const project = projectWith('export {}\n')
    const elsewhere = projectWith('export {}\n')
    symlinkSync(join(elsewhere, 'src'), join(project, 'lib'), 'junction')
    expect(ownPath(join(project, 'intlify.config.json'), 'lib/app.ts')).toBeUndefined()
  })

  test('a module no file holds has none', () => {
    expect(ownPath(config, 'src/made.ts')).toBeUndefined()
  })
})

describe('isFile', () => {
  test('a file is one, and a directory, a missing path and one below a file are not', () => {
    const project = projectWith('export {}\n')
    expect(isFile(join(project, 'src/app.ts'))).toBe(true)
    expect(isFile(join(project, 'src'))).toBe(false)
    expect(isFile(join(project, 'none.ts'))).toBe(false)
    expect(isFile(join(project, 'src/app.ts/3'))).toBe(false)
  })
})

describe('pagePath', () => {
  test("a page beside the project's own is told of by its path", () => {
    expect(pagePath(config, resolve(root, 'docs/about.html'), false)).toBe('docs/about.html')
  })

  test('a page outside the project is told of too, as the build serves it', () => {
    expect(pagePath(config, resolve(root, '../index.html'), false)).toBe('../index.html')
  })

  test("a dependency's page is not told of", () => {
    const page = 'node_modules/vendor/tester.html'
    expect(pagePath(config, resolve(root, page), false)).toBeUndefined()
    expect(pagePath(config, resolve(root, '..', page), false)).toBeUndefined()
  })

  test('the page of the project is told of only while no file holds it', () => {
    const project = projectWith('export {}\n')
    const at = join(project, 'intlify.config.json')
    for (const development of [false, true]) {
      expect(pagePath(at, join(project, 'index.html'), development)).toBe('index.html')
    }
    // The address of a site's front page, which names no file.
    expect(pagePath(at, project, true)).toBe('index.html')
    writeFileSync(join(project, 'index.html'), '')
    expect(pagePath(at, join(project, 'index.html'), false)).toBeUndefined()
    expect(pagePath(at, project, true)).toBeUndefined()
  })

  test('an address the dev server answers is a page only when a file holds it', () => {
    const project = projectWith('export {}\n')
    const at = join(project, 'intlify.config.json')
    expect(pagePath(at, join(project, 'about.html'), true)).toBeUndefined()
    expect(pagePath(at, join(project, 'src'), true)).toBeUndefined()
    writeFileSync(join(project, 'about.html'), '')
    expect(pagePath(at, join(project, 'about.html'), true)).toBe('about.html')
  })
})

describe('madeFrom', () => {
  test('a project is made from its configuration, its page, its sources and what is kept', () => {
    const project = projectWith('export {}\n')
    for (const path of ['src/lib/a.ts', 'src/.cache/b.ts', 'src/node_modules/c.ts']) {
      mkdirSync(join(project, path, '..'), { recursive: true })
      writeFileSync(join(project, path), '')
    }
    mkdirSync(join(project, '.intlify/store'), { recursive: true })
    writeFileSync(join(project, '.intlify/store/ja.json'), '{}')
    // A file that is not there yet is watched for, and so is a new one.
    expect(madeFrom(join(project, 'web.json')).sort()).toEqual(
      [
        'web.json',
        'index.html',
        'src',
        'src/app.ts',
        'src/lib',
        'src/lib/a.ts',
        '.intlify',
        '.intlify/store',
        '.intlify/store/ja.json'
      ]
        .map(path => join(project, path))
        .sort()
    )
  })

  test('what is not there yet is waited for', () => {
    const project = projectWith('export {}\n')
    const config = join(project, 'empty/intlify.config.json')
    expect(madeFrom(config)).toEqual(
      ['intlify.config.json', 'index.html', 'src', '.intlify'].map(path =>
        join(project, 'empty', path)
      )
    )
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
  test('what is said of the messages is warned, and becomes what was reported', () => {
    const { server, logged } = devServer()
    expect(reportUntranslated(server, '1 message:\n  a in ja', '')).toBe('1 message:\n  a in ja')
    expect(logged).toEqual(['warn [intlify] 1 message:\n  a in ja'])
  })

  test('what was reported is not warned again', () => {
    const { server, logged } = devServer()
    expect(reportUntranslated(server, 'a in ja', 'a in ja')).toBe('a in ja')
    expect(logged).toEqual([])
  })

  test('that there is none becomes what was reported without a warning', () => {
    const { server, logged } = devServer()
    expect(reportUntranslated(server, '', 'a in ja')).toBe('')
    expect(logged).toEqual([])
  })

  test('before the dev server is configured, nothing is reported', () => {
    expect(reportUntranslated(undefined, 'a in ja', '')).toBe('')
  })
})

describe('reportDeferred', () => {
  test('how much is put off is said, and becomes what was reported', () => {
    const { server, logged } = devServer()
    expect(reportDeferred(server, 'Deferred: 1 place', '')).toBe('Deferred: 1 place')
    expect(logged).toEqual(['info [intlify] Deferred: 1 place'])
  })

  test('what was reported is not said again', () => {
    const { server, logged } = devServer()
    expect(reportDeferred(server, 'Deferred: 1 place', 'Deferred: 1 place')).toBe(
      'Deferred: 1 place'
    )
    expect(logged).toEqual([])
  })

  test('a project where nothing is put off is told of nothing', () => {
    const { server, logged } = devServer()
    expect(reportDeferred(server, '', '')).toBe('')
    expect(logged).toEqual([])
  })

  test('that nothing is put off any more is said', () => {
    const { server, logged } = devServer()
    expect(reportDeferred(server, '', 'Deferred: 1 place')).toBe('')
    expect(logged).toEqual(['info [intlify] No place is deferred any more'])
  })

  test('before the dev server is configured, nothing is reported', () => {
    expect(reportDeferred(undefined, 'Deferred: 1 place', '')).toBe('')
  })
})

describe('reportWarnings', () => {
  const word = ({ project, outside }: Warnings, news: number | undefined): WordedWarnings =>
    worded(telling({ listed: project, outside, news }))
  const none: Warnings = { project: [], outside: [] }

  test('a reader is told of each warning, and then only of new ones', () => {
    const { server, logged } = devServer()
    const told = reportWarnings(server, { project: [MARKUP], outside: [] }, new Map(), word)
    reportWarnings(server, { project: [MARKUP, INBOX], outside: [] }, told, word)
    expect(logged).toEqual([
      `warn [intlify] ${warned([MARKUP])}`,
      `warn [intlify] ${warnedAgain([INBOX])}`
    ])
  })

  test('a reader is told of what only the build tool finds alone', () => {
    const { server, logged } = devServer()
    const outside = [kind(UNREAD, 'lib/a.ts:1:1')]
    reportWarnings(server, { project: [], outside }, new Map(), word)
    expect(logged).toEqual([`warn [intlify] ${warned([], outside)}`])
  })

  test('without a new warning, nothing is logged', () => {
    const { server, logged } = devServer()
    const told = reportWarnings(server, none, new Map(), word)
    expect(reportWarnings(server, none, told, word)).toEqual(new Map())
    expect(logged).toEqual([])
  })

  test('before the dev server is configured, nobody is told', () => {
    const told = new Map()
    expect(reportWarnings(undefined, { project: [MARKUP], outside: [] }, told, word)).toBe(told)
  })
})

describe('schedule', () => {
  beforeEach(() => {
    vi.useFakeTimers()
  })

  test('it is done once the delay has passed', () => {
    const run = vi.fn<() => void>()
    const pending: Pending = { timer: undefined }
    schedule(pending, run)
    vi.advanceTimersByTime(99)
    expect(run).not.toHaveBeenCalled()
    vi.advanceTimersByTime(1)
    expect(run).toHaveBeenCalledOnce()
    expect(pending.timer).toBeUndefined()
  })

  test('asked for again while it waits, it starts to wait again', () => {
    const [first, second] = [vi.fn<() => void>(), vi.fn<() => void>()]
    const pending: Pending = { timer: undefined }
    schedule(pending, first)
    vi.advanceTimersByTime(60)
    schedule(pending, second)
    vi.advanceTimersByTime(60)
    expect(second).not.toHaveBeenCalled()
    vi.advanceTimersByTime(40)
    expect(first).not.toHaveBeenCalled()
    expect(second).toHaveBeenCalledOnce()
  })

  test('it keeps no process running that is done otherwise', () => {
    vi.useRealTimers()
    const pending: Pending = { timer: undefined }
    schedule(pending, () => {})
    expect(pending.timer?.hasRef()).toBe(false)
    clearTimeout(pending.timer)
  })
})

describe('invalidateGenerated', () => {
  test('the generated modules and the units are invalidated in each environment, and nothing else', () => {
    const { server, invalidated } = devServer()
    invalidateGenerated(server, config)
    expect(invalidated).toEqual([
      'catalog-module',
      'ja-module',
      'app-module',
      'ja-module at the edge',
      'edge-module'
    ])
  })
})
