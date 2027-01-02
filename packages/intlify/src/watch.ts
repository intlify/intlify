/**
 * @license MIT
 * @author kazuya kawaguchi (a.k.a. kazupon)
 */

/**
 * Which files the integration builds from, and how the dev server and a
 * watching build answer a change to one.
 *
 * @module
 */

import { readdirSync, readFileSync, realpathSync, statSync } from 'node:fs'
import { dirname, isAbsolute, join, relative, resolve, sep } from 'node:path'

import { newIn, without } from './warnings.ts'

import type { ServedPage, UnreadModule, WordedWarnings } from './native.ts'
import type { Told, Warnings } from './warnings.ts'

/**
 * The dev server, as far as the integration uses it.
 */
export type DevServer = {
  /** Where the server logs, whether it logs what a page's console says, and what it does without. */
  readonly config: {
    readonly logger: { info(message: string): void; warn(message: string): void }
    readonly server?: {
      readonly forwardConsole?: { readonly logLevels?: readonly string[] }
      readonly hmr?: unknown
      readonly ws?: unknown
    }
  }
  /** The modules the server has served, in each of its environments. */
  readonly environments: Readonly<
    Record<
      string,
      {
        readonly moduleGraph: {
          readonly idToModuleMap: ReadonlyMap<string, unknown>
          invalidateModule(module: never): void
        }
      }
    >
  >
  /** The connection to the page. */
  readonly ws: {
    send(payload: { type: 'full-reload' }): void
    on(event: string, listener: (data: never) => void): void
  }
}

/**
 * A page the dev server served.
 */
export type Served = {
  /** The page, as the build tool gave it. */
  readonly page: ServedPage
  /** What its file held then, or `undefined` where no file holds it. */
  readonly source: string | undefined
}

/**
 * A module that was read and that no analysis reads.
 */
export type Unread = {
  /** The module, as a reader is told of it. */
  readonly module: UnreadModule
  /** Whether a file held it then, as none holds one that a plugin makes up. */
  readonly wasFile: boolean
}

/**
 * What the dev server is waiting to do once.
 */
export type Pending = {
  /** The timer that does it, while it is waiting. */
  timer: ReturnType<typeof setTimeout> | undefined
}

/** The prefix of an id this integration resolves. */
export const RESOLVED = '\0'
/** The page every project has, at its root, whose text the project's own warnings name. */
export const PAGE = 'index.html'
/** How long the dev server waits for more of the same before it reloads the page, or logs. */
export const DELAY_MS = 100
/** The prefix of the id of each module this integration generates. */
export const GENERATED = `${RESOLVED}virtual:intlify/`
/** The query of a module that gives the file's text or its address, and holds none of its code. */
const ASIDE = /[?&](?:raw|url)(?:&|$)/
/** The query of a module that starts a worker of the file. */
const WORKER = /[?&](?:shared)?worker(?:&|$)/

/**
 * The configuration file's path.
 *
 * @param root - The Vite root.
 * @param config - The configuration file, relative to the root, when one is given.
 * @returns The path of the given file, or of `intlify.config.json`, below the root.
 */
export function configPath(root: string, config: string | undefined): string {
  return resolve(root, config ?? 'intlify.config.json')
}

/**
 * A file's path from the project root, with `/` separators.
 *
 * @param config - The configuration file's path; its directory is the project root.
 * @param file - The file's path.
 * @returns The path from the project root, starting with `..` for a file outside it.
 */
export function projectPath(config: string, file: string): string {
  return relative(resolve(config, '..'), file).split(sep).join('/')
}

/**
 * The file a module's id names.
 *
 * @param id - The module's id.
 * @returns The file's path, or `undefined` for an id that is no path, as one a plugin makes up.
 */
export function fileOf(id: string): string | undefined {
  return isAbsolute(id) ? id.split('?', 1)[0] : undefined
}

/**
 * Whether a file belongs to the project's kept registry or Store.
 *
 * @param config - The configuration file's path; its directory is the project root.
 * @param file - The file's path.
 * @returns Whether the file is under the project's `.intlify` directory.
 */
export function isKept(config: string, file: string): boolean {
  return projectPath(config, file).startsWith('.intlify/')
}

/**
 * The path of a module below the project root, when it is a source unit: a
 * script under `src`, outside any hidden directory and any `node_modules`,
 * as the workflow captures the units. A module that only starts a worker of
 * such a file, or gives its text or address, is none.
 *
 * @param config - The configuration file's path; its directory is the project root.
 * @param id - The module's id.
 * @returns The path with `/` separators, or `undefined`.
 */
export function unitPath(config: string, id: string): string | undefined {
  const file = ASIDE.test(id) || WORKER.test(id) ? undefined : fileOf(id)
  if (file === undefined || !/\.(?:m?ts|m?js)$/.test(file) || /\.d\.m?ts$/.test(file)) {
    return undefined
  }
  const path = projectPath(config, file)
  const directories = path.split('/').slice(0, -1)
  if (
    directories[0] !== 'src' ||
    directories.some(name => name.startsWith('.') || name === 'node_modules')
  ) {
    return undefined
  }
  return path
}

/**
 * Whether a path from the project root leads to a file that is not the
 * project's own: one outside the root, or a dependency's.
 *
 * @param path - The path, as {@link projectPath} gives it.
 * @returns Whether it does.
 */
export function isOutside(path: string): boolean {
  return (
    path === '..' ||
    path.startsWith('../') ||
    /^[a-z]:/i.test(path) ||
    path.split('/').includes('node_modules')
  )
}

/**
 * The path of a module below the project root, when the build bundles it
 * and no analysis reads it: a script in the project, outside any
 * `node_modules`, that is no source unit, such as one outside `src`, a
 * `.tsx` file, or one in a hidden directory. A module that starts a worker
 * is told by its worker's file; one that gives a file's text or its address
 * bundles no code of it.
 *
 * @param config - The configuration file's path; its directory is the project root.
 * @param id - The module's id.
 * @returns The path with `/` separators, or `undefined`.
 */
export function unreadPath(config: string, id: string): string | undefined {
  const file = fileOf(id)
  if (
    file === undefined ||
    (ASIDE.test(id) && !WORKER.test(id)) ||
    !/\.(?:[mc]?[jt]s|[jt]sx)$/i.test(file) ||
    /\.d\.[mc]?ts$/i.test(file)
  ) {
    return undefined
  }
  const path = projectPath(config, file)
  return isOutside(path) || unitPath(config, file) !== undefined ? undefined : path
}

/**
 * Whether each build of a watch makes a module anew, whatever became of its
 * file: a source unit, which the binding lowers, or a page, whose text is
 * read while Vite makes it.
 *
 * @param config - The configuration file's path; its directory is the project root.
 * @param id - The module's id.
 * @returns Whether it does.
 */
export function isRemade(config: string, id: string): boolean {
  return unitPath(config, id) !== undefined || fileOf(id)?.endsWith('.html') === true
}

/**
 * Whether the dev server logs what a page's console warns of, as Vite does
 * when it is asked to, or when a coding agent runs it.
 *
 * @param server - The dev server.
 * @returns Whether it does.
 */
export function forwardsWarnings(server: DevServer): boolean {
  return server.config.server?.forwardConsole?.logLevels?.includes('warn') ?? false
}

/**
 * Whether the pages of a dev server can tell it anything.
 *
 * @param server - The dev server.
 * @returns Whether they can, as they can but where it is told to have no connection to them.
 */
export function isConnected(server: DevServer | undefined): boolean {
  return server?.config.server?.ws !== false
}

/**
 * Whether a dev server can have its open pages loaded again.
 *
 * @param server - The dev server.
 * @returns Whether it can, as it can but where it is told to update none, or to have no connection to them.
 */
export function canReload(server: DevServer | undefined): boolean {
  return isConnected(server) && server?.config.server?.hmr !== false
}

/**
 * The path below the project root of the file a module is, when that is not
 * the path it is imported by: where letters' case makes no difference, or
 * through a link.
 *
 * @param config - The configuration file's path; its directory is the project root.
 * @param path - The path the module is imported by, below the project root.
 * @returns The file's own path with `/` separators; `undefined` when it is `path`, or no file of the project holds the module.
 */
export function ownPath(config: string, path: string): string | undefined {
  try {
    const root = realpathSync.native(dirname(config))
    const own = relative(root, realpathSync.native(join(root, path)))
      .split(sep)
      .join('/')
    return own === path || isOutside(own) ? undefined : own
  } catch {
    return undefined
  }
}

/**
 * Whether a path leads to a file.
 *
 * @param path - The path, or `undefined` where there is none.
 * @returns Whether it does.
 */
export function isFile(path: string | undefined): boolean {
  try {
    return path !== undefined && statSync(path).isFile()
  } catch {
    return false
  }
}

/**
 * The text a file holds.
 *
 * @param path - The path.
 * @returns The text, or `undefined` where the path leads to none that can be read.
 */
export function textOf(path: string): string | undefined {
  try {
    return readFileSync(path, 'utf8')
  } catch {
    return undefined
  }
}

/**
 * Look at the files of what the dev server served a while ago, which it is not
 * asked for again once they are gone: forget each page and module whose file
 * is, and take a page that was served as its file held it as that is now. One
 * that another plugin makes of its file, such as a template, stays as it was
 * served, since the file does not hold its text.
 *
 * @param pages - The pages, by their file.
 * @param modules - The modules, by their id.
 */
export function lookAgainAt(pages: Map<string, Served>, modules: Map<string, Unread>): void {
  for (const [file, { page, source }] of pages) {
    if (source === undefined) {
      continue
    }
    const html = textOf(file)
    if (html === undefined) {
      pages.delete(file)
    } else if (page.html === source) {
      pages.set(file, { page: { ...page, html }, source: html })
    }
  }
  for (const [id, { wasFile }] of modules) {
    if (wasFile && !isFile(fileOf(id))) {
      modules.delete(id)
    }
  }
}

/**
 * The path below the project root of a page the build tool serves, when the
 * project's warnings do not name its text themselves.
 *
 * @param config - The configuration file's path; its directory is the project root.
 * @param filename - The page's file, as the build tool names it.
 * @param development - Whether a dev server serves it. An application that renders its own pages hands the server each address it answers, which no file holds; the page they are made from is named as `index.html`, unless that is a file.
 * @returns The path with `/` separators, or `undefined`: for the project's own `index.html`, a dependency's page, and one only the dev server names.
 */
export function pagePath(
  config: string,
  filename: string,
  development: boolean
): string | undefined {
  const path = projectPath(config, filename)
  if (path === PAGE || path === '') {
    return isFile(join(dirname(config), PAGE)) ? undefined : PAGE
  }
  const isServed = !path.split('/').includes('node_modules') && (!development || isFile(filename))
  return isServed ? path : undefined
}

/**
 * What a production build is made from, for a build that watches: the
 * configuration, the page, and what `src` and `.intlify` hold. A build that
 * stops before it reads any of them is made again once one changes.
 *
 * @param config - The configuration file's path; its directory is the project root.
 * @returns The files, and the directories a new file may come in.
 */
export function madeFrom(config: string): string[] {
  const root = dirname(config)
  return [config, join(root, PAGE), ...['src', '.intlify'].flatMap(name => below(join(root, name)))]
}

/**
 * A directory and all it holds, but hidden names and `node_modules`.
 *
 * @param directory - The directory.
 * @returns The paths; the directory's alone when there is none yet.
 */
function below(directory: string): string[] {
  let entries
  try {
    entries = readdirSync(directory, { withFileTypes: true })
  } catch {
    return [directory]
  }
  const paths = entries
    .filter(({ name }) => !name.startsWith('.') && name !== 'node_modules')
    .flatMap(entry => {
      const path = join(directory, entry.name)
      return entry.isDirectory() ? below(path) : [path]
    })
  return [directory, ...paths]
}

/**
 * Whether a change to a file changes what the integration builds.
 *
 * @param config - The configuration file's path; its directory is the project root.
 * @param file - The changed file's path.
 * @returns Whether the file is a source unit, a kept file or the configuration.
 */
export function isWatchedChange(config: string, file: string): boolean {
  return (
    unitPath(config, file) !== undefined || isKept(config, file) || relative(config, file) === ''
  )
}

/**
 * Warn of the messages shown as their source text, once for each text.
 *
 * @param server - The dev server, once it is configured.
 * @param text - What the binding says of them; empty when there is none.
 * @param reported - The text last reported.
 * @returns The text reported now, which is `reported` when nothing was.
 */
export function reportUntranslated(
  server: DevServer | undefined,
  text: string,
  reported: string
): string {
  if (server === undefined || text === reported) {
    return reported
  }
  if (text !== '') {
    server.config.logger.warn(`[intlify] ${text}`)
  }
  return text
}

/**
 * Give the warnings a reader was not told of yet.
 *
 * @param server - The dev server, once it is configured.
 * @param warnings - The warnings now.
 * @param told - What the reader was told of before.
 * @param word - What words those to tell of for one log entry, with how many of
 *   their places are news, or `undefined` where the reader was told of none before.
 * @returns What the reader is told of now, which is `told` before the server is configured.
 */
export function reportWarnings(
  server: DevServer | undefined,
  warnings: Warnings,
  told: Told,
  word: (fresh: Warnings, news: number | undefined) => WordedWarnings
): Told {
  if (server === undefined) {
    return told
  }
  const { fresh, places, now } = newIn(warnings, told)
  if (fresh.project.length + fresh.outside.length === 0) {
    return now
  }
  const { text, unsaid } = word(fresh, told.size > 0 ? places : undefined)
  server.config.logger.warn(`[intlify] ${text}`)
  return without(now, unsaid)
}

/**
 * Say why an update of the registry was refused, once for each reason, as a
 * tool may write many files at once.
 *
 * @param server - The dev server.
 * @param reason - Why the update was refused.
 * @param reported - The reason last reported.
 * @returns The reason reported now.
 */
export function reportRefusal(server: DevServer, reason: string, reported: string): string {
  if (reason !== reported) {
    server.config.logger.warn(`[intlify] the identity registry was not updated:\n${reason}`)
  }
  return reason
}

/**
 * Say what falls back to another locale, once for each list.
 *
 * @param server - The dev server, once it is configured.
 * @param fallbacks - What falls back, worded for one log entry; empty where nothing does.
 * @param reported - What was last reported.
 * @returns What is reported now, which is `reported` when nothing was.
 */
export function reportFallbacks(
  server: DevServer | undefined,
  fallbacks: string,
  reported: string
): string {
  if (server === undefined || fallbacks === reported) {
    return reported
  }
  if (fallbacks !== '') {
    server.config.logger.info(`[intlify] ${fallbacks}`)
  }
  return fallbacks
}

/**
 * Say how much of the project its author put off, once for each count.
 *
 * @param server - The dev server, once it is configured.
 * @param deferred - What there is to say of it, empty where nothing is put off.
 * @param reported - What was last reported, empty where nothing was.
 * @returns What is reported now, which is `reported` when nothing was.
 */
export function reportDeferred(
  server: DevServer | undefined,
  deferred: string,
  reported: string
): string {
  if (server === undefined || deferred === reported) {
    return reported
  }
  server.config.logger.info(
    `[intlify] ${deferred === '' ? 'No place is deferred any more' : deferred}`
  )
  return deferred
}

/**
 * Do something once it is no longer asked for again for {@link DELAY_MS}, so
 * a burst of changes, such as the files one update writes, or of modules,
 * such as those a page loads, does it once.
 *
 * @param pending - What is already waiting, which starts to wait again.
 * @param run - What to do. It keeps no process running that is done otherwise.
 */
export function schedule(pending: Pending, run: () => void): void {
  clearTimeout(pending.timer)
  pending.timer = setTimeout(() => {
    pending.timer = undefined
    run()
  }, DELAY_MS)
  pending.timer.unref()
}

/**
 * Invalidate every generated module and every lowered unit. A unit is
 * lowered again too: its handles number the messages of the whole project,
 * so a message added elsewhere can move them.
 *
 * @param server - The dev server.
 * @param config - The configuration file's path; its directory is the project root.
 */
export function invalidateGenerated(server: DevServer, config: string): void {
  for (const { moduleGraph } of Object.values(server.environments)) {
    for (const [id, module] of moduleGraph.idToModuleMap) {
      if (id.startsWith(GENERATED) || unitPath(config, id) !== undefined) {
        moduleGraph.invalidateModule(module as never)
      }
    }
  }
}

/**
 * Invalidate one module, where the server has served it.
 *
 * @param server - The dev server.
 * @param id - The ID of the module.
 */
export function invalidateModule(server: DevServer, id: string): void {
  for (const { moduleGraph } of Object.values(server.environments)) {
    const module = moduleGraph.idToModuleMap.get(id)
    if (module !== undefined) {
      moduleGraph.invalidateModule(module as never)
    }
  }
}
