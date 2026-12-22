/**
 * @license MIT
 * @author kazuya kawaguchi (a.k.a. kazupon)
 */

/**
 * Which files the integration builds from, and how the dev server answers a
 * change to one.
 *
 * @module
 */

import { relative, resolve, sep } from 'node:path'

/**
 * The dev server, as far as the integration uses it.
 */
export type DevServer = {
  /** Where the server logs. */
  readonly config: { readonly logger: { info(message: string): void; warn(message: string): void } }
  /** The modules the server has served. */
  readonly moduleGraph: {
    readonly idToModuleMap: ReadonlyMap<string, unknown>
    invalidateModule(module: never): void
  }
  /** The connection to the page. */
  readonly ws: { send(payload: { type: 'full-reload' }): void }
}

/**
 * A reload the dev server is waiting to send.
 */
export type PendingReload = {
  /** The timer that sends the reload, while one is waiting. */
  timer: ReturnType<typeof setTimeout> | undefined
}

/** The prefix of an id this integration resolves. */
export const RESOLVED = '\0'
/** How long the dev server waits for more changes before it reloads the page. */
export const RELOAD_DELAY_MS = 100
const GENERATED = `${RESOLVED}virtual:intlify/`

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
 * as the workflow captures the units.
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
 * Warn of the messages shown as their source text, once for each list.
 *
 * @param server - The dev server, once it is configured.
 * @param lines - The messages, one line each.
 * @param reported - The list last reported, joined as it was warned.
 * @returns The list reported now, which is `reported` when nothing was.
 */
export function reportUntranslated(
  server: DevServer | undefined,
  lines: readonly string[],
  reported: string
): string {
  const text = lines.join('\n  ')
  if (server === undefined || text === reported) {
    return reported
  }
  if (lines.length > 0) {
    server.config.logger.warn(
      `[intlify] ${lines.length} message(s) show their source text until translated (run \`intlify sync\`):\n  ${text}`
    )
  }
  return text
}

/**
 * Warn of the diagnostics that stop nothing, once for each list.
 *
 * @param server - The dev server, once it is configured.
 * @param kinds - The warnings, one entry for each kind of them.
 * @param count - How many diagnostics they are.
 * @param reported - The list last reported, as it was warned.
 * @returns The list reported now, which is `reported` when nothing was.
 */
export function reportWarnings(
  server: DevServer | undefined,
  kinds: readonly string[],
  count: number,
  reported: string
): string {
  const text = kinds.length > 0 ? warned(kinds, count) : ''
  if (server === undefined || text === reported) {
    return reported
  }
  if (kinds.length > 0) {
    server.config.logger.warn(`[intlify] ${text}`)
  }
  return text
}

/**
 * Say what falls back to another locale, once for each list.
 *
 * @param server - The dev server, once it is configured.
 * @param lines - What falls back, one line for each requested locale.
 * @param reported - The list last reported, joined as it was logged.
 * @returns The list reported now, which is `reported` when nothing was.
 */
export function reportFallbacks(
  server: DevServer | undefined,
  lines: readonly string[],
  reported: string
): string {
  const text = lines.join('\n  ')
  if (server === undefined || text === reported) {
    return reported
  }
  if (lines.length > 0) {
    server.config.logger.info(`[intlify] ${fallingBack(lines)}`)
  }
  return text
}

/**
 * Say what falls back, for one log entry.
 *
 * @param lines - What falls back, one line for each requested locale.
 * @returns The text, without a prefix.
 */
export function fallingBack(lines: readonly string[]): string {
  return `${lines.join('\n  ')}\n  \`intlify status\` shows each`
}

/**
 * Say what the warnings are, for one log entry: how many there are, then
 * each kind, with what it means, how to fix it and each place it is at,
 * every line indented under the first.
 *
 * @param kinds - The warnings, one entry for each kind of them.
 * @param count - How many diagnostics they are.
 * @returns The text, without a prefix.
 */
export function warned(kinds: readonly string[], count: number): string {
  return `${count} diagnostic(s) stop nothing:\n  ${kinds.join('\n').replaceAll('\n', '\n  ')}`
}

/**
 * Reload the page once changes stop for {@link RELOAD_DELAY_MS}, so a burst
 * of changes, such as the files one update writes, reloads it once.
 *
 * @param server - The dev server.
 * @param pending - The reload already waiting, which is started again.
 */
export function scheduleReload(server: DevServer, pending: PendingReload): void {
  if (pending.timer !== undefined) {
    clearTimeout(pending.timer)
  }
  pending.timer = setTimeout(() => {
    pending.timer = undefined
    server.ws.send({ type: 'full-reload' })
  }, RELOAD_DELAY_MS)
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
  for (const [id, module] of server.moduleGraph.idToModuleMap) {
    if (id.startsWith(GENERATED) || unitPath(config, id) !== undefined) {
      server.moduleGraph.invalidateModule(module as never)
    }
  }
}
