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
 * On the dev server, any of them being created, changed or deleted
 * regenerates the modules, lowers the units again and reloads the page, once
 * for a burst of changes such as the files one update writes.
 *
 * A production build is made from one state of the project. It begins by
 * reading the configuration, the identity registry, the Store and the
 * sources, and every module and unit it generates is made from that state:
 * a build during which any of them changes stops, naming what changed. The
 * catalog, each locale module and each lowered unit carry the same link
 * identity, and the runtime refuses a module of another build. Once the
 * build wrote its output, it writes `intlify-release.json` beside it, the
 * Release manifest, which records what the build read, the definition each
 * message selected in each locale, and the digest of each written file
 * that holds a generated module or a lowered unit. The dev server's
 * modules carry no identity.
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

import { nativeBinding } from './native.ts'
import {
  configPath,
  fallingBack,
  invalidateGenerated,
  isWatchedChange,
  reportFallbacks,
  reportUntranslated,
  reportWarnings,
  RESOLVED,
  scheduleReload,
  unitPath,
  warned
} from './watch.ts'

import type { BuildBasis, FailurePlace, NativeBinding, ReleaseOutput } from './native.ts'
import type { DevServer, PendingReload } from './watch.ts'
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
}

const CATALOG = 'virtual:intlify/locales'
const LOCALE = 'virtual:intlify/locale/'
const SERVICES = 'virtual:intlify/services'

/** The Release manifest's file, at the top of the build's output. */
const RELEASE_MANIFEST = 'intlify-release.json'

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
  let reported = ''
  let warnedAbout = ''
  let fellBack = ''
  const profile = options.profile ?? null
  // On the dev server, a failed build is shown where it is about; a build
  // shows what failed without the frames of the plugin and the binding.
  const built = <T>(build: () => T): T => {
    try {
      return build()
    } catch (error) {
      throw development ? placed(config, error) : bare(error)
    }
  }
  let devServer: DevServer | undefined
  const reload: PendingReload = { timer: undefined }
  // What the production build being made began from, and the module IDs of
  // the units lowered, kept across the builds of a watch, which may reuse a
  // unit lowered before without lowering it again.
  let basis: BuildBasis | undefined
  const lowered = new Set<string>()
  return {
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
    },
    configureServer(server) {
      devServer = server as unknown as DevServer
    },
    buildStart() {
      basis = development ? undefined : built(() => native().buildBasis(config, profile))
    },
    resolveId(id, importer, resolveOptions) {
      if (id === CATALOG || id === SERVICES || id.startsWith(LOCALE)) {
        return RESOLVED + id
      }
      // A unit's import that is not relative may still name a unit, through
      // an alias or a path mapping, which the analysis does not follow. Vite
      // hands this hook the path an alias makes, not what the unit wrote, so
      // the stop names the importing unit; its place shows the import.
      if (importer === undefined || id.startsWith('.') || id.startsWith('\0')) {
        return undefined
      }
      const from = unitPath(config, importer)
      if (from === undefined) {
        return undefined
      }
      return this.resolve(id, importer, { ...resolveOptions, skipSelf: true }).then(resolved => {
        const target =
          resolved === null || resolved.external === true
            ? undefined
            : unitPath(config, resolved.id)
        if (target !== undefined && resolved !== null) {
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
          const {
            code,
            warnings: kinds,
            warned: count,
            fallbacks
          } = native().catalogModule(config, profile, development, basis)
          if (development) {
            warnedAbout = reportWarnings(devServer, kinds, count, warnedAbout)
            fellBack = reportFallbacks(devServer, fallbacks, fellBack)
          } else {
            if (kinds.length > 0) {
              this.warn(warned(kinds, count))
            }
            if (fallbacks.length > 0) {
              this.info(fallingBack(fallbacks))
            }
          }
          return code
        })
      }
      if (id === RESOLVED + SERVICES) {
        // The same for every project, so nothing about the build can fail it.
        return native().servicesModule()
      }
      if (id.startsWith(RESOLVED + LOCALE)) {
        const locale = id.slice(RESOLVED.length + LOCALE.length)
        return built(() => {
          const code = native().localeModule(config, profile, locale, development, basis)
          if (development) {
            reported = reportUntranslated(
              devServer,
              native().untranslated(config, profile),
              reported
            )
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
      const unit = built(() =>
        native().transformUnit(config, profile, path, code, development, basis)
      )
      if (unit === null) {
        lowered.delete(id)
        return undefined
      }
      lowered.add(id)
      return { code: unit, map: null }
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
        if (basis === undefined || dir === undefined) {
          return
        }
        const pinned = basis
        const outputs: ReleaseOutput[] = []
        for (const output of Object.values(bundle)) {
          if (output.type === 'chunk') {
            const held = releaseOutput(output.fileName, output.moduleIds, lowered)
            if (held !== undefined) {
              outputs.push({ ...held, code: readFileSync(join(dir, output.fileName)) })
            }
          }
        }
        const source = built(() => native().releaseManifest(config, profile, pinned, outputs))
        writeFileSync(join(dir, RELEASE_MANIFEST), source)
      }
    },
    hotUpdate({ file, server }) {
      // Every environment of the dev server is told; the page's is the one
      // these modules are served to, and it is told first.
      if (this.environment.name !== 'client') {
        return undefined
      }
      if (!isWatchedChange(config, file)) {
        return undefined
      }
      const dev = server as unknown as DevServer
      if (options.devUpdates === true && unitPath(config, file) !== undefined) {
        try {
          const changed = native().devUpdate(config, profile)
          if (changed !== '') {
            dev.config.logger.info(`[intlify] identity registry updated: ${changed}`)
          }
        } catch (error) {
          // The reason says what settles it: the IDs the edit replaced, and
          // the `intlify registry confirm` that keeps them.
          dev.config.logger.warn(
            `[intlify] the identity registry was not updated:\n${error instanceof Error ? error.message : String(error)}`
          )
        }
      }
      invalidateGenerated(dev, config)
      scheduleReload(dev, reload)
      return []
    }
  }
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
 * @returns The same value, an error's stack being its first line alone.
 */
function bare(error: unknown): unknown {
  if (error instanceof Error) {
    error.stack = `${error.name}: ${error.message}`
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
