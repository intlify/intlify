/**
 * @license MIT
 * @author kazuya kawaguchi (a.k.a. kazupon)
 */

import { createRequire } from 'node:module'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'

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
   * @returns The lowered code, or `null` when the unit uses no intrinsic.
   */
  transformUnit(config: string, profile: string | null, path: string, code: string): string | null
  /**
   * Generate one locale's module.
   *
   * @param config - The configuration file's path.
   * @param profile - The profile to use, or `null` when the file declares one.
   * @param locale - A requested locale.
   * @returns The module's code.
   */
  localeModule(config: string, profile: string | null, locale: string): string
  /**
   * Generate the module listing each locale's module.
   *
   * @param config - The configuration file's path.
   * @param profile - The profile to use, or `null` when the file declares one.
   * @returns The module's code.
   */
  catalogModule(config: string, profile: string | null): string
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
