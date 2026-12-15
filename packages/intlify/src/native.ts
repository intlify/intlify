/**
 * @license MIT
 * @author kazuya kawaguchi (a.k.a. kazupon)
 */

import { createRequire } from 'node:module'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'

/**
 * Where the first declaration a failed build names is. A call that prepares
 * the build throws an `Error` with it as `place` when the failure names one.
 */
export interface FailurePlace {
  /** The unit's path below the project root, with `/` separators. */
  readonly path: string
  /** The line, from 1. */
  readonly line: number
  /** The column in characters, from 1. */
  readonly column: number
}

/**
 * The functions of the experimental N-API binding.
 */
export interface NativeBinding {
  /**
   * Lower one source unit.
   *
   * @param config - The configuration file's path.
   * @param profile - The profile to use, or `null` when the file declares one.
   * @param path - The unit's path below the project root, with `/` separators.
   * @param code - The unit's current code.
   * @param development - Whether this is a development build.
   * @returns The lowered code, or `null` when the unit uses no intrinsic.
   */
  transformUnit(
    config: string,
    profile: string | null,
    path: string,
    code: string,
    development: boolean
  ): string | null
  /**
   * Generate one locale's module.
   *
   * @param config - The configuration file's path.
   * @param profile - The profile to use, or `null` when the file declares one.
   * @param locale - A requested locale.
   * @param development - Whether an untranslated message formats its source text.
   * @returns The module's code.
   */
  localeModule(config: string, profile: string | null, locale: string, development: boolean): string
  /**
   * Generate the module of the locale services the locale modules share.
   *
   * @returns The module's code, the same for every project.
   */
  servicesModule(): string
  /**
   * Generate the module listing each locale's module.
   *
   * @param config - The configuration file's path.
   * @param profile - The profile to use, or `null` when the file declares one.
   * @param development - Whether this is a development build.
   * @returns The module's code.
   */
  catalogModule(config: string, profile: string | null, development: boolean): string
  /**
   * List what a development build shows as source text.
   *
   * @param config - The configuration file's path.
   * @param profile - The profile to use, or `null` when the file declares one.
   * @returns One line per untranslated message and locale.
   */
  untranslated(config: string, profile: string | null): string[]
  /**
   * List the diagnostics of the analysis that stop nothing.
   *
   * @param config - The configuration file's path.
   * @param profile - The profile to use, or `null` when the file declares one.
   * @param development - Whether this is a development build.
   * @returns One line per warning: the place and text it is about, and what it reports.
   */
  warnings(config: string, profile: string | null, development: boolean): string[]
  /**
   * Update the identity registry in a development session.
   *
   * @param config - The configuration file's path.
   * @param profile - The profile to use, or `null` when the file declares one.
   * @returns What changed, or an empty string when nothing did.
   */
  devUpdate(config: string, profile: string | null): string
}

let binding: NativeBinding | undefined

/**
 * Load the binding built beside this module by `vp run intlify#build:native`.
 *
 * @returns The binding.
 */
export function nativeBinding(): NativeBinding {
  if (binding === undefined) {
    const require = createRequire(import.meta.url)
    const path = join(dirname(fileURLToPath(import.meta.url)), 'intlify_napi.node')
    try {
      binding = require(path) as NativeBinding
    } catch (error) {
      throw new Error(
        `intlify: the native binding is not built at ${path}; run \`vp run intlify#build:native\``,
        { cause: error }
      )
    }
  }
  return binding
}
