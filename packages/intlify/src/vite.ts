/**
 * @license MIT
 * @author kazuya kawaguchi (a.k.a. kazupon)
 */

/**
 * The Vite build integration.
 *
 * It lowers the project's source units, which replaces each authoring
 * intrinsic and turns the module into a factory a Localizer instantiates, and
 * it serves the generated modules the runtime loads. Lowering never writes
 * the identity registry: a declaration the registry does not cover fails the
 * build, and `intlify identity update` settles it.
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
 * On the dev server, any of them being created, changed or deleted
 * regenerates the modules, lowers the units again and reloads the page, once
 * for a burst of changes such as the files one update writes.
 *
 * On the dev server, a message without a translation shows its source text,
 * and the server log lists them. With `devUpdates`, the dev server is an
 * explicitly enabled development session: when a source unit is created,
 * changed or deleted, the registry is updated before the page reloads, as a
 * separate operation that publishes only what it can prove. A change that
 * needs an explicit decision is reported instead of published, with the IDs
 * its edit replaced and the `intlify identity confirm` command that keeps
 * them; the session never takes such a decision itself.
 *
 * @module
 */

import { readFileSync } from 'node:fs'
import { relative, resolve, sep } from 'node:path'

import { nativeBinding } from './native.ts'

import type { FailurePlace, NativeBinding } from './native.ts'
import type { Plugin } from 'vite'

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
}

type DevServer = {
  readonly config: { readonly logger: { info(message: string): void; warn(message: string): void } }
  readonly moduleGraph: {
    readonly idToModuleMap: ReadonlyMap<string, unknown>
    invalidateModule(module: never): void
  }
  readonly ws: { send(payload: { type: 'full-reload' }): void }
}

const CATALOG = 'virtual:intlify/locales'
// How long the dev server waits for more changes before it reloads the page.
const RELOAD_DELAY_MS = 100
const LOCALE = 'virtual:intlify/locale/'
const RESOLVED = '\0'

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
  let root = process.cwd()
  let config = resolve(root, options.config ?? 'intlify.config.json')
  let development = false
  let reported = ''
  const profile = options.profile ?? null
  const report = (server: DevServer | undefined, lines: string[]): void => {
    const text = lines.join('\n  ')
    if (server !== undefined && text !== reported) {
      reported = text
      if (lines.length > 0) {
        server.config.logger.warn(
          `[intlify] ${lines.length} message(s) show their source text until translated (run \`intlify sync\`):\n  ${text}`
        )
      }
    }
  }
  // On the dev server, a failed build is shown where it is about.
  const built = <T>(build: () => T): T => {
    try {
      return build()
    } catch (error) {
      throw development ? placed(config, error) : error
    }
  }
  let devServer: DevServer | undefined
  let pendingReload: ReturnType<typeof setTimeout> | undefined
  const reloadSoon = (server: DevServer): void => {
    if (pendingReload !== undefined) {
      clearTimeout(pendingReload)
    }
    pendingReload = setTimeout(() => {
      pendingReload = undefined
      server.ws.send({ type: 'full-reload' })
    }, RELOAD_DELAY_MS)
  }
  return {
    name: 'intlify',
    enforce: 'pre',
    config() {
      // The runtime imports the generated modules, which only this plugin
      // can resolve.
      return { optimizeDeps: { exclude: ['intlify'] } }
    },
    configResolved(resolved) {
      root = resolved.root
      config = resolve(root, options.config ?? 'intlify.config.json')
      development = resolved.command === 'serve'
    },
    configureServer(server) {
      devServer = server as unknown as DevServer
    },
    resolveId(id) {
      if (id === CATALOG || id.startsWith(LOCALE)) {
        return RESOLVED + id
      }
      return undefined
    },
    load(id) {
      if (id === RESOLVED + CATALOG) {
        return built(() => native().catalogModule(config, profile, development))
      }
      if (id.startsWith(RESOLVED + LOCALE)) {
        const locale = id.slice(RESOLVED.length + LOCALE.length)
        return built(() => {
          const code = native().localeModule(config, profile, locale, development)
          if (development) {
            report(devServer, native().untranslated(config, profile))
          }
          return code
        })
      }
      return undefined
    },
    transform(code, id) {
      const path = unitPath(config, id)
      if (path === undefined) {
        return undefined
      }
      const lowered = built(() => native().transformUnit(config, profile, path, code, development))
      return lowered === null ? undefined : { code: lowered, map: null }
    },
    hotUpdate({ file, server }) {
      // Every environment of the dev server is told; the page's is the one
      // these modules are served to, and it is told first.
      if (this.environment.name !== 'client') {
        return undefined
      }
      const dev = server as unknown as DevServer
      const unit = unitPath(config, file) !== undefined
      if (!unit && !isKept(config, file) && relative(config, file) !== '') {
        return undefined
      }
      if (unit && options.devUpdates === true) {
        try {
          const changed = native().devUpdate(config, profile)
          if (changed !== '') {
            dev.config.logger.info(`[intlify] identity registry updated: ${changed}`)
          }
        } catch (error) {
          // The reason says what settles it: the IDs the edit replaced, and
          // the `intlify identity confirm` that keeps them.
          dev.config.logger.warn(
            `[intlify] the identity registry was not updated:\n${error instanceof Error ? error.message : String(error)}`
          )
        }
      }
      for (const [id, module] of dev.moduleGraph.idToModuleMap) {
        if (id.startsWith(RESOLVED + 'virtual:intlify/') || unitPath(config, id) !== undefined) {
          dev.moduleGraph.invalidateModule(module as never)
        }
      }
      reloadSoon(dev)
      return []
    }
  }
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

/**
 * Whether a file belongs to the project's kept registry or Store.
 *
 * @param config - The configuration file's path; its directory is the project root.
 * @param file - The file's path.
 * @returns Whether the file is under the project's `.intlify` directory.
 */
export function isKept(config: string, file: string): boolean {
  const path = relative(resolve(config, '..'), file).split(sep).join('/')
  return path.startsWith('.intlify/')
}

/**
 * The path of a module below the project root, when it is a source unit.
 *
 * @param config - The configuration file's path; its directory is the project root.
 * @param id - The module's id.
 * @returns The path with `/` separators, or `undefined`.
 */
export function unitPath(config: string, id: string): string | undefined {
  const file = id.split('?', 1)[0]
  if (!/\.(?:m?ts|m?js)$/.test(file) || /\.d\.m?ts$/.test(file)) {
    return undefined
  }
  const path = relative(resolve(config, '..'), file).split(sep).join('/')
  return path.startsWith('src/') ? path : undefined
}
