/**
 * @license MIT
 * @author kazuya kawaguchi (a.k.a. kazupon)
 */

/**
 * The Vite build integration.
 *
 * It lowers the project's source units, which replaces each authoring
 * intrinsic and turns the module into a factory a Localizer instantiates, and
 * it serves the generated modules the runtime loads, with the module of the
 * locale services they share. Lowering never writes the identity registry: a
 * declaration the registry does not cover fails the build, and
 * `intlify registry update` settles it.
 *
 * Each unit and module is built from a build of the whole project, so one
 * fails for a declaration in another. The dev server shows such a failure on
 * the first declaration it names, with a code frame there. A build names the
 * place only in the failure's message, since it shows every failure on the
 * module that failed.
 *
 * The generated modules depend on every source unit, the configuration and
 * the kept files under `.intlify`, none of which they import, and so does
 * each lowered unit, whose handles number the messages of the whole project.
 * One build of the project therefore serves every module of the dev server,
 * until any of those files is created, changed or deleted: that regenerates
 * the modules, lowers the units again and reloads the page, once for a burst
 * of changes such as the files one update writes. A watcher may tell of a
 * change late, or not at all, so the server also looks at the files itself:
 * where a page loads, before it makes the catalog or the module of a locale,
 * and where the code of a unit is not what the build read. A change it finds
 * does the same. With `server.hmr: false`, which has no page loaded again, an
 * open page goes on with the project as it was, until a page loads.
 *
 * A production build is made from one state of the project. It begins by
 * reading the configuration, the identity registry, the Store and the
 * sources, once for all its modules. While a warning of the project remains
 * that fails `intlify status --check`, whether the application loads the
 * runtime or not, or it serves another page than `index.html` with text a
 * reader sees, it stops once it has read its modules, before it empties the
 * directory it writes to, and names them all; and it stops where its bundle
 * holds a module that no analysis reads, such as one outside `src`.
 * `stopOnWarnings: false` builds anyway. The dev server logs the same where
 * it starts, and what is new as it comes, and stops at none; a test run,
 * which serves its tests too, leaves out the page and the module.
 *
 * What the author of the project put off with `intlify defer` stops neither
 * and is not listed: a production build says where it begins how many places
 * there are, as their text may ship as it is written, and the dev server says
 * so where it starts and as the number changes.
 *
 * A production build reads the files again once it has read its modules, and
 * once it wrote its output, and stops, naming what changed, when they are
 * not as they were where it began. The catalog, each locale module and each
 * lowered unit carry the same link identity, and the runtime refuses a
 * module of another build. Once the build wrote its output, it writes
 * `intlify-release.json` beside it, the Release manifest, which records what
 * the build read, the definition each message selected in each locale, and
 * the digest of each written file that holds a generated module or a lowered
 * unit. The dev server's modules carry no identity.
 *
 * On the dev server, each page also checks itself while it runs, unless
 * `devCheck` is `false`: its console and the server's log say each text it
 * shows that did not pass through Intlify, whatever wrote it. The modules of
 * a development build record what passed; a production build holds nothing
 * of the check or the record, whatever `devCheck` says.
 *
 * A requested locale the configuration lets fall back shows a message it has
 * no translation of in another locale. A build and the dev server log how
 * many messages of each locale do, and stop at none.
 *
 * On the dev server, any other message without a translation shows its
 * source text, and the server log lists them. With `devUpdates`, the dev
 * server is an explicitly enabled development session: when a source unit is
 * created, changed or deleted, the registry is updated before the page
 * reloads, as a separate operation that publishes only what it can prove. A
 * change that needs an explicit decision is reported instead of published,
 * with the IDs its edit replaced and the `intlify registry confirm` command
 * that keeps them; the session never takes such a decision itself.
 *
 * @module
 */

import { readFileSync, writeFileSync } from 'node:fs'
import { dirname, join, relative, resolve, sep } from 'node:path'
import { fileURLToPath } from 'node:url'

import { heldIn } from './bundled.ts'
import { nativeBinding } from './native.ts'
import { isPageReport, keyOf, PAGE_REPORT, said } from './report.ts'
import { beside } from './warnings.ts'
import {
  canReload,
  configPath,
  fileOf,
  forwardsWarnings,
  GENERATED,
  invalidateGenerated,
  invalidateModule,
  isConnected,
  isFile,
  isOutside,
  isRemade,
  isWatchedChange,
  lookAgainAt,
  madeFrom,
  ownPath,
  PAGE,
  pagePath,
  projectPath,
  reportDeferred,
  reportFallbacks,
  reportRefusal,
  reportUntranslated,
  reportWarnings,
  RESOLVED,
  schedule,
  textOf,
  unitPath,
  unreadPath
} from './watch.ts'

import type { BuildEnv } from './bundled.ts'
import type {
  Build,
  DevelopmentBuild,
  FailurePlace,
  FilesNamed,
  NativeBinding,
  ProductionBuild,
  ProjectWarnings,
  ReleaseOutput,
  Telling,
  TransformedUnit,
  UnreadModule,
  WarningKind,
  WordedWarnings
} from './native.ts'
import type { Told, Warnings } from './warnings.ts'
import type { DevServer, Pending, Served, Unread } from './watch.ts'
import type { Plugin } from 'vite'

export { isKept, unitPath } from './watch.ts'

/**
 * What the integration takes.
 */
export interface IntlifyOptions {
  /** The configuration file, relative to the Vite root (default: `intlify.config.json`). */
  readonly config?: string
  /** The profile to use when the file declares several. */
  readonly profile?: string
  /**
   * Update the identity registry while the dev server runs, as source units
   * are created, changed or deleted (default: `false`). Builds never do.
   */
  readonly devUpdates?: boolean
  /**
   * Stop a production build while a warning remains that fails
   * `intlify status --check`, or when the build serves another page with
   * text a reader sees or bundles a module no analysis reads (default:
   * `true`). The dev server stops at none of these. Whatever this is, both
   * stop at a module they cannot make, such as one with a statement at its
   * top that formats a message.
   */
  readonly stopOnWarnings?: boolean
  /**
   * On the dev server, have each page say, in its console and in the
   * server's log, the text it shows that did not pass through Intlify
   * (default: `true`). It stops nothing, and a production build is the same
   * either way.
   */
  readonly devCheck?: boolean
}

/**
 * What a build of one environment is made from and found, or what the dev
 * server serves.
 */
type State = {
  /** What a production build makes its modules from, once it began. */
  build?: ProductionBuild
  /** The project's warnings that stop a production build, and those that do not. */
  stopping: readonly WarningKind[]
  passing: readonly WarningKind[]
  /**
   * The module IDs of the units lowered, kept across the builds of a watch,
   * which may reuse a unit lowered before without lowering it again.
   */
  readonly lowered: Set<string>
  /** Each page served whose text the project's warnings do not name, by its file. */
  readonly pages: Map<string, Served>
  /** Each module read that no analysis reads, by its ID. */
  readonly unread: Map<string, Unread>
}

/** A build, as far as what stops it asks of the build tool. */
type Building = {
  /** Whether it watches, to be made again. */
  readonly meta: { readonly watchMode: boolean }
  /** The IDs of the modules it read. */
  getModuleIds(): Iterable<string>
  warn(message: string): void
}

/**
 * What Vitest hands a plugin for each project it tests, as far as this one
 * asks for it. A version that cannot keep the modules it transformed has
 * neither.
 */
type VitestContext = {
  /** The run, which forgets what it holds of a file once told to. */
  readonly vitest: { invalidateFile(file: string): void }
  /** Have `keyOf` say what else a module's code follows from, or `false` to keep none of it. */
  defineCacheKeyGenerator?(keyOf: (module: { readonly id: string }) => false | undefined): void
  /** The same, as an earlier version names it. A later one warns of the name. */
  experimental_defineCacheKeyGenerator?: VitestContext['defineCacheKeyGenerator']
}

/** What a hook asks where an import leads. */
type Resolving = {
  resolve(
    id: string,
    importer: string,
    options: { skipSelf: boolean; custom: Readonly<Record<string, unknown>> }
  ): Promise<{ readonly id: string } | null>
}

const CATALOG = 'virtual:intlify/locales'
const LOCALE = 'virtual:intlify/locale/'
const SERVICES = 'virtual:intlify/services'
/** What a development build records what passed through Intlify with. */
const PASSED = 'virtual:intlify/passed'
/** The check of the running page. */
const PAGE_CHECK = 'virtual:intlify/page'
/** The script of a page of the project's on the dev server, and of another page. */
const OWN_PAGE = 'virtual:intlify/page/own'
const OTHER_PAGE = 'virtual:intlify/page/other'

/** What a module without a file has before its ID in its address on the dev server. */
const ADDRESS = '/@id/'

/** The mark, among the options of the plugins, of what this plugin asks itself. */
const ASKED = 'intlify'

/** The Release manifest's file, at the top of the build's output. */
const RELEASE_MANIFEST = 'intlify-release.json'

/**
 * The ID the dev server gives the module of a worker that a page starts
 * without `type: 'module'`, which it serves as a script.
 */
const CLASSIC_WORKER = /[?&]worker_file&type=classic(?:&|$)/u

/**
 * Create the integration.
 *
 * @param options - Where the configuration is, and which profile to use.
 * @param native - The binding to use, for tests.
 * @returns The Vite plugin.
 */
export default function intlify(
  options: IntlifyOptions = {},
  native: () => NativeBinding = nativeBinding
): Plugin {
  let config = configPath(process.cwd(), options.config)
  let development = false
  // What a build gives its modules as `import.meta.env`.
  let env: BuildEnv = {}
  // Whether a test runner serves the project. It serves the tests and pages
  // of its own beside the application, and neither is what a build bundles.
  let testing = false
  // Whether this bundles a worker, which is a build within the application's.
  let inWorker = false
  let reported = ''
  let fellBack = ''
  // How much of the project its author put off, as it was last said.
  let putOff = ''
  let told: Told = new Map()
  // Why the last update of the registry was refused, if it was.
  let refusal = ''
  const profile = options.profile ?? null
  const stopOnWarnings = options.stopOnWarnings ?? true
  const devCheck = options.devCheck ?? true
  // On the dev server, a failed build is shown where it is about; a build
  // shows what failed without the frames of the plugin and the binding.
  const built = <T>(build: () => T): T => {
    try {
      return build()
    } catch (error) {
      throw development ? placed(config, error) : bare(error)
    }
  }
  // The dev server that was started last, which logs.
  let devServer: DevServer | undefined
  // Each that is open. A program may start another with the same plugin.
  const servers = new Set<DevServer>()
  // The one of each environment, open or not.
  const owners = new WeakMap<object, DevServer>()
  // The one a hook is called for, or the last, where the call does not say.
  const serverOf = (context: unknown): DevServer | undefined => {
    const { environment } = (context ?? {}) as { readonly environment?: object }
    return (environment === undefined ? undefined : owners.get(environment)) ?? devServer
  }
  // The scripts under `src` that a test runner was told it may keep, as the
  // patterns exclude them, each with what has it forget the script.
  const kept = new Map<string, () => void>()
  const reload: Pending = { timer: undefined }
  const log: Pending = { timer: undefined }
  // The texts the pages of the dev server reported since a source changed.
  const unlocalized = new Set<string>()
  // Each environment is built by itself, which may be at the same time as
  // another. The dev server serves them all as one application.
  const states = new WeakMap<object, State>()
  let latest = begun()
  const stateOf = (context: unknown): State => {
    const { environment } = (context ?? {}) as { readonly environment?: object }
    if (development || environment === undefined) {
      return latest
    }
    const state = states.get(environment) ?? begun()
    states.set(environment, state)
    return state
  }
  // A module read from `path`, which the pattern excludes from the units, if any.
  const readModule = (id: string, path: string, pattern?: string): Unread => ({
    module: { path, file: ownPath(config, path), pattern },
    wasFile: isFile(fileOf(id))
  })
  // What the dev server serves every module from, whichever environment asks.
  let serving: DevelopmentBuild | undefined
  const served = (): DevelopmentBuild => (serving ??= native().serverStart(config, profile))
  // What a build of the environment a hook is called for makes its modules from.
  const buildOf = (context: unknown): ProductionBuild => {
    const state = stateOf(context)
    return (state.build ??= native().buildStart(config, profile))
  }
  // The configuration's pattern that excludes a script under `src`, when one
  // does: as the build read it, or, for the dev server, as it is now. While
  // that cannot be read, none does, and each module that needs the project
  // shows why.
  const excludedBy = (context: unknown, path: string): string | undefined => {
    if (!development) {
      return buildOf(context).excludedBy(path) ?? undefined
    }
    try {
      return native().excludedBy(config, profile, path) ?? undefined
    } catch {
      return undefined
    }
  }
  // The path of a source unit below the project root, when `id` is one: a
  // script under `src` that no pattern excludes.
  const sourcePath = (context: unknown, id: string): string | undefined => {
    const path = unitPath(config, id)
    return path === undefined || excludedBy(context, path) !== undefined ? undefined : path
  }
  // Whether the dev server asks where an import of `importer` leads only
  // because the unit names the file of `path` by its URL. The server watches
  // such a file, and asks for it in the way it asks for an import that an
  // alias has led there, so only what the unit writes tells the two apart.
  const isNamedByUrl = async (context: Resolving, importer: string, path: string) => {
    const file = fileOf(importer) ?? importer
    let named: FilesNamed
    try {
      named = native().filesNamed(projectPath(config, file), readFileSync(file, 'utf8'))
    } catch {
      return false
    }
    const leadsThere = async (written: string): Promise<boolean> => {
      const options = { skipSelf: true, custom: { [ASKED]: true } }
      const led = await context.resolve(written, importer, options)
      return led !== null && unitPath(config, led.id) === path
    }
    const anyLeadsThere = async (written: readonly string[]): Promise<boolean> =>
      (await Promise.all(written.map(leadsThere))).includes(true)
    const urls = named.urls.map(url => url.split(/[?#]/, 1)[0])
    const isUrl =
      urls.some(url => unitPath(config, resolve(dirname(file), url)) === path) ||
      (await anyLeadsThere(urls))
    // An import by a relative path is followed, so nothing stops at it.
    return (
      isUrl && !(await anyLeadsThere(named.imports.filter(specifier => !specifier.startsWith('.'))))
    )
  }
  // What a build throws where it stops at its end. Rollup makes a build of a
  // watch that does again only once a file that the stop names changes.
  const atEnd = (context: Building, stop: unknown): unknown =>
    context.meta.watchMode && stop instanceof Error
      ? Object.assign(stop, { watchFiles: [...madeFrom(config), ...context.getModuleIds()] })
      : stop
  // The warnings as one text, which says whether they stop a build, or how
  // many are news to a reader who was told of others before.
  const worded = ({ project, outside }: Warnings, how: Partial<Telling> = {}): WordedWarnings =>
    native().warningsText(
      {
        listed: project,
        outside,
        beside: [],
        stops: false,
        news: undefined,
        stopsCommands: false,
        ...how
      },
      config,
      profile
    )
  // Say what a production build stops at, or only warn of it when the build
  // is told to go on. A command lists `all` of the project's own beside them.
  const stopAt = (context: Building, warnings: Warnings, all: readonly WarningKind[] = []) => {
    if (warnings.project.length + warnings.outside.length === 0) {
      return
    }
    if (!stopOnWarnings) {
      context.warn(worded(warnings, { beside: all }).text)
      return
    }
    throw atEnd(context, bare(new Error(worded(warnings, { beside: all, stops: true }).text)))
  }
  // Tell the reader of the dev server's log what is new among the warnings.
  const tell = (warnings: Warnings, stopsCommands = false): Told =>
    reportWarnings(devServer, warnings, told, (fresh, news) =>
      worded(fresh, {
        beside: news === undefined ? [] : beside(fresh.project, warnings.project),
        news,
        stopsCommands
      })
    )
  // Log the project's warnings, and what only the build tool finds, but what
  // a reader was told of before.
  const logSoon = () => {
    if (testing) {
      return
    }
    schedule(log, () => {
      const { pages, unread } = latest
      lookAgainAt(pages, unread)
      let project: ProjectWarnings
      try {
        project = served().warnings()
      } catch {
        // Each module that needs the project shows why it cannot be read.
        return
      }
      const outside = served().outsideWarnings(
        [...pages.values()].map(({ page }) => page),
        [...unread.values()].map(({ module }) => module)
      )
      const now = tell({ project: project.kinds, outside }, project.stopsCommands)
      // What only a whole build finds is not gone while none can be made.
      told = project.whole ? now : new Map([...told, ...now])
      putOff = reportDeferred(devServer, project.deferred, putOff)
    })
  }
  // Whether a change to a file changes what the dev server makes, or says. A
  // script under `src` that the patterns exclude, such as a test, does not.
  const isChange = (context: unknown, file: string): boolean =>
    projectPath(config, file) === PAGE ||
    (isWatchedChange(config, file) &&
      (unitPath(config, file) === undefined || sourcePath(context, file) !== undefined))
  // Have every module that was made of the project made again. All of them,
  // of each server, since the next look compares the files with the next
  // build alone.
  const invalidate = () => {
    for (const server of servers) {
      invalidateGenerated(server, config)
    }
    for (const [path, forget] of kept) {
      if (excludedBy(undefined, path) === undefined) {
        kept.delete(path)
        forget()
      }
    }
  }
  // Once a page changed, have each module made again, as the check of the page
  // is given what is put off of it, and say again what there is to say.
  const retell = () => {
    invalidate()
    unlocalized.clear()
    logSoon()
  }
  // Once a file of the project changed, have it read again too.
  const renew = () => {
    serving?.changed()
    retell()
  }
  // Have each open page loaded again, as it holds modules of the project as
  // it was, which one made now may not fit. A test runner's page is its own,
  // and loads what it needs by itself.
  const reloadSoon = () => {
    if (testing) {
      return
    }
    schedule(reload, () => {
      for (const { ws } of servers) {
        ws.send({ type: 'full-reload' })
      }
    })
  }
  // What the dev server makes a module from, the files looked at first, as no
  // one may have told of a change.
  const servedNow = (): DevelopmentBuild => {
    const build = served()
    if (build.lookAgain()) {
      renew()
      reloadSoon()
    }
    return build
  }
  // What it makes the catalog and the module of a locale from, which a page
  // may ask for long after it loaded. Where that page cannot be loaded again,
  // it goes on with the project as it was when one loaded last.
  const servedOpen = (context: unknown): DevelopmentBuild =>
    testing || canReload(serverOf(context)) ? servedNow() : served()
  const plugin: Plugin & { configureVitest(context: VitestContext): void } = {
    name: 'intlify',
    enforce: 'pre',
    config() {
      // The runtime imports the generated modules, which only this plugin
      // can resolve.
      return { optimizeDeps: { exclude: ['intlify'] } }
    },
    configResolved(resolved) {
      config = configPath(resolved.root, options.config)
      development = resolved.command === 'serve'
      env = resolved.env
      inWorker = resolved.isWorker
      // Vite runs a plugin that was given no name too.
      const plugins = resolved.plugins as readonly { readonly name?: string }[]
      testing = plugins.some(({ name }) => name?.startsWith('vitest'))
      // A test asks for `intlify/dev` by its URL, which the dev server
      // serves from where this package is, linked from elsewhere or not.
      resolved.server.fs.allow.push(dirname(besideThis('dev.js')))
    },
    configureServer(server) {
      const dev = server as unknown as DevServer
      devServer = dev
      serving = undefined
      invalidate()
      servers.add(dev)
      for (const environment of Object.values(dev.environments)) {
        owners.set(environment, dev)
      }
      latest = begun()
      told = new Map()
      putOff = ''
      refusal = ''
      dev.ws.on(PAGE_REPORT, (report: unknown) => {
        if (!isPageReport(report)) {
          return
        }
        const texts = report.texts.filter(({ text }) => {
          const key = keyOf(text)
          const isNew = !unlocalized.has(key)
          unlocalized.add(key)
          return isNew
        })
        // Vite may log what a page's console warns of, which says the same,
        // and a test runner does.
        if (texts.length > 0 && !testing && !forwardsWarnings(dev)) {
          dev.config.logger.warn(`[intlify] ${said({ ...report, texts })}`)
        }
      })
    },
    buildStart() {
      if (development) {
        logSoon()
        return
      }
      const state = stateOf(this)
      latest = state
      state.pages.clear()
      state.unread.clear()
      if (this.meta.watchMode || inWorker) {
        // Before anything stops the build, or nothing would start it again.
        // The bundle of a worker is not told that a build watches, and is
        // used again until a file it asked to watch changes.
        for (const path of madeFrom(config)) {
          this.addWatchFile(path)
        }
      }
      const build = built(() => native().buildStart(config, profile))
      state.build = build
      // The build of the application gives the project's warnings, whether
      // it loads the runtime or not; that of a worker in it has no more.
      state.stopping = inWorker ? [] : build.stopping()
      state.passing = inWorker ? [] : build.passing()
      const { stopping, passing } = state
      if (passing.length > 0) {
        const all = [...stopping, ...passing]
        this.warn(worded({ project: passing, outside: [] }, { beside: all }).text)
      }
      const deferred = inWorker ? '' : build.deferred()
      if (deferred !== '') {
        this.info(deferred)
      }
    },
    transformIndexHtml: {
      // Before another plugin changes the page, as its file holds it.
      order: 'pre',
      handler(html, { filename }) {
        // Before the page asks for its modules. No open page is loaded again,
        // since this one may take its place, and that would call this one off.
        if (serving?.lookAgain() === true) {
          renew()
        }
        const { pages } = stateOf(this)
        const path = pagePath(config, filename, development)
        if (path !== undefined) {
          const isNew = pages.get(filename)?.page.html !== html
          // Its file may have changed though the page did not.
          const source = development ? textOf(filename) : undefined
          pages.set(filename, { page: { path, html }, source })
          if (development && isNew) {
            logSoon()
          }
        }
        const own = !isOutside(projectPath(config, filename))
        // A test may ask what a page of its runner holds, checked or not.
        if (!development || (own && !devCheck)) {
          return undefined
        }
        const check = own ? OWN_PAGE : OTHER_PAGE
        // It is made for each page that loads. What is put off may have changed
        // though nothing else did: a look compares the files with what a build
        // read, and there is none while none can be made of the sources.
        for (const server of servers) {
          invalidateModule(server, RESOLVED + check)
        }
        return [
          {
            tag: 'script',
            // By its address, since the one Vite gives a script written in a
            // page is not found again where the page's own has a space in it.
            attrs: { type: 'module', src: ADDRESS + check },
            injectTo: 'head-prepend'
          }
        ]
      }
    },
    buildEnd(error) {
      if (development || error !== undefined) {
        return
      }
      const { build, stopping, passing, pages } = stateOf(this)
      try {
        built(() => build?.check())
      } catch (changed) {
        throw atEnd(this, changed)
      }
      const served = [...pages.values()].map(({ page }) => page)
      const outside = served.length > 0 ? buildOf(this).outsideWarnings(served, []) : []
      stopAt(this, { project: stopping, outside }, [...stopping, ...passing])
    },
    // Vite calls this as a dev server closes, and only then. It calls
    // `buildEnd` too, but also at the end of each bundle of its pages, where
    // that server bundles them.
    closeBundle() {
      const closing = owners.get(this.environment)
      if (closing !== undefined) {
        servers.delete(closing)
      }
      if (servers.size === 0) {
        clearTimeout(log.timer)
      }
    },
    generateBundle(_options, bundle) {
      if (development) {
        return
      }
      // Only now is it known which modules the bundle holds.
      const { unread } = stateOf(this)
      const chunks = Object.values(bundle).filter(output => output.type === 'chunk')
      const isHeld = heldIn(this, chunks, env)
      const held: UnreadModule[] = []
      for (const [id, { module }] of unread) {
        if (isHeld(id)) {
          held.push(module)
          // A build may write its modules in several formats.
          unread.delete(id)
        }
      }
      if (held.length > 0) {
        stopAt(this, { project: [], outside: buildOf(this).outsideWarnings([], held) })
      }
    },
    resolveId(id, importer, resolveOptions) {
      if ([CATALOG, SERVICES, OWN_PAGE, OTHER_PAGE].includes(id) || id.startsWith(LOCALE)) {
        return RESOLVED + id
      }
      if (id === ADDRESS + OWN_PAGE || id === ADDRESS + OTHER_PAGE) {
        // A dev server that bundles the page asks for its script so.
        return RESOLVED + id.slice(ADDRESS.length)
      }
      if (id === PASSED || id === PAGE_CHECK) {
        return besideThis(id === PASSED ? 'passed.js' : 'page.js')
      }
      // A unit's import that is not relative may still name a unit, through
      // an alias or a path mapping, which the analysis does not follow. Vite
      // hands this hook the path an alias makes, not what the unit wrote, so
      // the stop names the importing unit; its place shows the import.
      if (
        importer === undefined ||
        id.startsWith('.') ||
        id.startsWith('\0') ||
        resolveOptions.custom?.[ASKED] !== undefined
      ) {
        return undefined
      }
      const from = sourcePath(this, importer)
      if (from === undefined) {
        return undefined
      }
      const asked = this.resolve(id, importer, { ...resolveOptions, skipSelf: true })
      return asked.then(async resolved => {
        const target =
          resolved === null || resolved.external === true
            ? undefined
            : sourcePath(this, resolved.id)
        if (
          target !== undefined &&
          resolved !== null &&
          !(development && (await isNamedByUrl(this, importer, target)))
        ) {
          this.error(
            `${from} imports the source unit ${target} through an alias or a path mapping, which Intlify does not follow; import it by a relative path, such as ${JSON.stringify(relativeSpecifier(importer, resolved.id))}`
          )
        }
        return undefined
      })
    },
    load(id) {
      if (id === RESOLVED + CATALOG) {
        return built(() => {
          const build: Build = development ? servedOpen(this) : buildOf(this)
          const { code, warnings, fallbacks } = build.catalogModule()
          if (testing) {
            // A test run is told of what the application it loads warns of.
            told = tell({ project: warnings, outside: [] })
          }
          if (development) {
            fellBack = reportFallbacks(devServer, fallbacks, fellBack)
          } else if (fallbacks !== '') {
            this.info(fallbacks)
          }
          return code
        })
      }
      if (id === RESOLVED + OWN_PAGE || id === RESOLVED + OTHER_PAGE) {
        const own = id === RESOLVED + OWN_PAGE
        const check = (): string => {
          // The files are looked at once the page asks for the catalog.
          const given = [own, JSON.stringify(served().deferredTexts())]
          return `checkPage(${[...given, ...(isConnected(serverOf(this)) ? ['import.meta.hot'] : [])].join(', ')})`
        }
        return `import { checkPage, passPage } from ${JSON.stringify(PAGE_CHECK)}\n${devCheck ? check() : 'passPage()'}\n`
      }
      if (id === RESOLVED + SERVICES) {
        // The same for every project, so nothing about the build can fail it.
        return native().servicesModule()
      }
      if (id.startsWith(RESOLVED + LOCALE)) {
        const locale = id.slice(RESOLVED.length + LOCALE.length)
        return built(() => {
          if (!development) {
            return buildOf(this).localeModule(locale)
          }
          const build = servedOpen(this)
          const code = build.localeModule(locale)
          reported = reportUntranslated(devServer, build.untranslated(), reported)
          return code
        })
      }
      return undefined
    },
    shouldTransformCachedModule({ id }) {
      // A build of a watch may take a module as the build before it left it,
      // without the hooks that read it. What is made of a unit numbers the
      // messages of the whole project, which a change to another unit
      // numbers anew, and what is found of a page is found by each build for
      // itself. A module no analysis reads is told of again by its path
      // alone: whether it, or any other, is made again is asked of the next
      // plugin.
      const path = unreadPath(config, id)
      if (path !== undefined) {
        stateOf(this).unread.set(id, readModule(id, path))
      }
      return isRemade(config, id) ? true : undefined
    },
    transform(code, id) {
      const { lowered, unread } = stateOf(this)
      const path = unitPath(config, id)
      const pattern = path === undefined ? undefined : excludedBy(this, path)
      const lower = (unit: string): TransformedUnit => {
        if (!development) {
          return buildOf(this).transformUnit(unit, code)
        }
        const build = served().holds(unit, code) ? served() : servedNow()
        return CLASSIC_WORKER.test(id)
          ? build.transformScript(unit, code)
          : build.transformUnit(unit, code)
      }
      const made =
        path === undefined || pattern !== undefined ? undefined : built(() => lower(path))
      // A path in `src` may be no file the analysis reads: one a pattern
      // excludes, one a plugin makes up, or a file's name in other letters'
      // case, which some systems take for it.
      const other = made?.unit === true ? undefined : (path ?? unreadPath(config, id))
      const known = unread.get(id)
      // The configuration may exclude it by another pattern than before.
      const isNews =
        other === undefined
          ? unread.delete(id)
          : known === undefined || known.module.pattern !== pattern
      if (isNews && other !== undefined) {
        unread.set(id, readModule(id, other, pattern))
      }
      if (isNews && development) {
        logSoon()
      }
      if (made?.code === undefined) {
        lowered.delete(id)
        return undefined
      }
      lowered.add(id)
      return { code: made.code, map: null }
    },
    writeBundle: {
      // Once the files are written, after the hooks of the plugins without
      // an order and one at a time, the manifest names the bytes each file
      // holds, read back from it. A plugin that changes a written file
      // later is not seen; `intlify release verify` finds it.
      order: 'post',
      sequential: true,
      handler(options, bundle) {
        const dir = options.dir ?? (options.file === undefined ? undefined : dirname(options.file))
        const { build, lowered } = stateOf(this)
        if (build === undefined || dir === undefined) {
          return
        }
        const outputs: ReleaseOutput[] = []
        for (const output of Object.values(bundle)) {
          if (output.type === 'chunk') {
            const held = releaseOutput(output.fileName, output.moduleIds, lowered)
            if (held !== undefined) {
              outputs.push({ ...held, code: readFileSync(join(dir, output.fileName)) })
            }
          }
        }
        const source = built(() => build.releaseManifest(outputs))
        writeFileSync(join(dir, RELEASE_MANIFEST), source)
      }
    },
    watchChange(file) {
      // The dev server of a test runner updates no page, and tells of a change
      // here alone. So does one that is told to update none, but its open pages
      // go on with the project as it was, until one loads.
      if (testing && isChange(this, file)) {
        renew()
      }
    },
    hotUpdate({ file, server }) {
      // Every environment of the dev server is told; the page's is the one
      // these modules are served to, and it is told first.
      if (this.environment.name !== 'client') {
        return undefined
      }
      if (file.endsWith('.html')) {
        // What it still shows as written once it loads is said again.
        retell()
      }
      if (!isChange(this, file)) {
        return undefined
      }
      const dev = server as unknown as DevServer
      if (options.devUpdates === true && unitPath(config, file) !== undefined) {
        try {
          const changed = native().devUpdate(config, profile)
          refusal = ''
          if (changed !== '') {
            dev.config.logger.info(`[intlify] identity registry updated: ${changed}`)
          }
        } catch (error) {
          // The reason says what settles it: the IDs the edit replaced, and
          // the `intlify registry confirm` that keeps them.
          const reason = error instanceof Error ? error.message : String(error)
          refusal = reportRefusal(dev, reason, refusal)
        }
      }
      if (!canReload(dev)) {
        // Its open pages cannot be told, and go on with the project as it was,
        // until one loads.
        return []
      }
      renew()
      if (projectPath(config, file) === PAGE) {
        // Vite has it loaded again by itself.
        return undefined
      }
      reloadSoon()
      return []
    },
    configureVitest(context) {
      // Vitest keeps each module it transformed on the disk, for as long as
      // the module's own code is the same. What is made of a unit follows
      // from others too: it numbers the messages of the whole project, and a
      // unit without one is written anew once what it imports has one. What
      // is generated follows from them all.
      const define = context.defineCacheKeyGenerator ?? context.experimental_defineCacheKeyGenerator
      define?.(({ id }) => {
        const path = unitPath(config, id)
        if (path === undefined) {
          return id.startsWith(GENERATED) ? false : undefined
        }
        if (excludedBy(undefined, path) === undefined) {
          return false
        }
        // It asks once for each module, and the patterns may take it in later.
        kept.set(path, () => context.vitest.invalidateFile(fileOf(id) ?? id))
        return undefined
      })
    }
  }
  return plugin
}

/**
 * The state before anything is built or served.
 *
 * @returns The state.
 */
function begun(): State {
  return {
    stopping: [],
    passing: [],
    lowered: new Set(),
    pages: new Map(),
    unread: new Map()
  }
}

/**
 * The path of a module of this package, which lies beside this one.
 *
 * @param file - The module's file.
 * @returns The path, with `/` separators.
 */
function besideThis(file: string): string {
  return join(dirname(fileURLToPath(import.meta.url)), file)
    .split(sep)
    .join('/')
}

/**
 * What a chunk holds of the Release: the catalog, locale modules, the
 * locale services, and lowered units.
 *
 * @param file - The chunk's file below the output directory.
 * @param ids - The IDs of the modules it holds.
 * @param units - The IDs of the units the build lowered.
 * @returns The output without its bytes, or `undefined` for a chunk that
 *   holds none of them.
 */
function releaseOutput(
  file: string,
  ids: readonly string[],
  units: ReadonlySet<string>
): Omit<ReleaseOutput, 'code'> | undefined {
  const roles = new Set<string>()
  const locales: string[] = []
  for (const id of ids) {
    if (id === RESOLVED + CATALOG) {
      roles.add('catalog')
    } else if (id === RESOLVED + SERVICES) {
      roles.add('services')
    } else if (id.startsWith(RESOLVED + LOCALE)) {
      roles.add('locale')
      locales.push(id.slice(RESOLVED.length + LOCALE.length))
    } else if (units.has(id)) {
      roles.add('unit')
    }
  }
  return roles.size === 0 ? undefined : { file, roles: [...roles], locales }
}

/**
 * The relative specifier by which the module at `importer` imports `target`.
 *
 * @param importer - The importing module's file.
 * @param target - The imported module's file.
 * @returns The specifier, starting with `./` or `../`.
 */
function relativeSpecifier(importer: string, target: string): string {
  const path = relative(dirname(importer), target).split(sep).join('/')
  return path.startsWith('.') ? path : `./${path}`
}

/**
 * A failure as a build shows it: an error keeps its message, which names
 * each place and what to do, and loses the stack of the plugin and the
 * binding, which says nothing about the application.
 *
 * @param error - What the binding threw.
 * @returns The same value, an error's stack being its message alone.
 */
function bare<T>(error: T): T {
  if (error instanceof Error) {
    // Vite shows what follows the message and its line break in the stack.
    error.stack = `${error.name}: ${error.message}\n`
  }
  return error
}

/**
 * Point a failed build at the first declaration it names, as the dev server
 * shows a failure: on the module of its `id`, with a code frame at its `loc`.
 *
 * @param config - The configuration file's path; its directory is the project root.
 * @param error - What the binding threw.
 * @returns The error, given the `id` and `loc` of its `place` when it has one.
 */
function placed(config: string, error: unknown): unknown {
  if (!(error instanceof Error)) {
    return error
  }
  const { place } = error as { place?: FailurePlace }
  if (place === undefined) {
    return error
  }
  const file = resolve(config, '..', place.path)
  return Object.assign(error, {
    id: file,
    loc: { file, line: place.line, column: columnIn(file, place) }
  })
}

/**
 * The column of a place as a location counts it, for Vite to point at it in
 * the file's code frame: in UTF-16 code units from 0, where a place counts
 * characters from 1.
 *
 * @param file - The file the place is in.
 * @param place - The place.
 * @returns The column, counted in the place's line of the file.
 */
function columnIn(file: string, place: FailurePlace): number {
  let source: string
  try {
    source = readFileSync(file, 'utf8')
  } catch {
    // Vite cannot frame a file it cannot read either.
    return place.column - 1
  }
  const line = source.split('\n')[place.line - 1] ?? ''
  // Characters are code points, as the place counts them.
  return Array.from(line)
    .slice(0, place.column - 1)
    .join('').length
}
