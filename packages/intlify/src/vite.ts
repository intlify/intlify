/**
 * @license MIT
 * @author kazuya kawaguchi (a.k.a. kazupon)
 */

/**
 * The Vite build integration.
 *
 * It lowers the project's source units, which replaces each authoring
 * intrinsic and turns the module into a factory a Localizer instantiates, and
 * it serves the generated modules the runtime loads. It never writes the
 * identity registry: a declaration the registry does not cover fails the
 * build, and `intlify identity update` settles it.
 *
 * @module
 */

import { relative, resolve, sep } from 'node:path'

import { nativeBinding } from './native.ts'

import type { NativeBinding } from './native.ts'
import type { Plugin } from 'vite'

/**
 * What the integration takes.
 */
export interface IntlifyOptions {
  /** The configuration file, relative to the Vite root (default: `intlify.config.json`). */
  readonly config?: string
  /** The profile to use when the file declares several. */
  readonly profile?: string
}

const CATALOG = 'virtual:intlify/locales'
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
  const profile = options.profile ?? null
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
    },
    resolveId(id) {
      if (id === CATALOG || id.startsWith(LOCALE)) {
        return RESOLVED + id
      }
      return undefined
    },
    load(id) {
      if (id === RESOLVED + CATALOG) {
        return native().catalogModule(config, profile)
      }
      if (id.startsWith(RESOLVED + LOCALE)) {
        return native().localeModule(config, profile, id.slice(RESOLVED.length + LOCALE.length))
      }
      return undefined
    },
    transform(code, id) {
      const path = unitPath(config, id)
      if (path === undefined) {
        return undefined
      }
      const lowered = native().transformUnit(config, profile, path, code)
      return lowered === null ? undefined : { code: lowered, map: null }
    }
  }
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
