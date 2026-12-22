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
 * What a production build read, each part as a `sha256:` digest. Each call
 * of the build after {@link NativeBinding.buildBasis} passes it back, and
 * fails, naming what changed, when the project is no longer in that state.
 */
export interface BuildBasis {
  /** The members of the configuration the build read. */
  readonly configuration: string
  /** The files of the identity registry. */
  readonly registry: string
  /** The Store file of each requested locale. */
  readonly store: string
  /** The bytes of each source unit. */
  readonly sources: string
}

/**
 * One file a production build wrote that holds a generated module or a
 * lowered unit.
 */
export interface ReleaseOutput {
  /** The file's path below the output directory, with `/` separators. */
  readonly file: string
  /** What it holds: `catalog`, `locale`, `services`, or `unit`. */
  readonly roles: readonly string[]
  /** The locales of the locale modules it holds. */
  readonly locales: readonly string[]
  /** Its bytes, as the build wrote them. */
  readonly code: Uint8Array
}

/**
 * The functions of the experimental N-API binding.
 */
export interface NativeBinding {
  /**
   * Begin a production build: prepare it from the project's files, and say
   * what it read.
   *
   * @param config - The configuration file's path.
   * @param profile - The profile to use, or `null` when the file declares one.
   * @returns The basis each later call of the build passes.
   */
  buildBasis(config: string, profile: string | null): BuildBasis
  /**
   * Lower one source unit.
   *
   * @param config - The configuration file's path.
   * @param profile - The profile to use, or `null` when the file declares one.
   * @param path - The unit's path below the project root, with `/` separators.
   * @param code - The unit's current code.
   * @param development - Whether this is a development build.
   * @param basis - What the production build began from.
   * @returns The lowered code, or `null` when the unit uses no intrinsic.
   */
  transformUnit(
    config: string,
    profile: string | null,
    path: string,
    code: string,
    development: boolean,
    basis?: BuildBasis
  ): string | null
  /**
   * Generate one locale's module.
   *
   * @param config - The configuration file's path.
   * @param profile - The profile to use, or `null` when the file declares one.
   * @param locale - A requested locale.
   * @param development - Whether an untranslated message formats its source text.
   * @param basis - What the production build began from.
   * @returns The module's code.
   */
  localeModule(
    config: string,
    profile: string | null,
    locale: string,
    development: boolean,
    basis?: BuildBasis
  ): string
  /**
   * Generate the module of the locale services the locale modules share.
   *
   * @returns The module's code, the same for every project.
   */
  servicesModule(): string
  /**
   * Generate the module listing each locale's module, and list what the
   * build reports and does not stop at, from one preparation of the project.
   *
   * @param config - The configuration file's path.
   * @param profile - The profile to use, or `null` when the file declares one.
   * @param development - Whether this is a development build.
   * @param basis - What the production build began from.
   * @returns The module's code, the warnings, one entry for each kind with what it means, how to fix it and each place it is at, how many diagnostics they are, and one line for each requested locale that shows messages in another.
   */
  catalogModule(
    config: string,
    profile: string | null,
    development: boolean,
    basis?: BuildBasis
  ): {
    readonly code: string
    readonly warnings: string[]
    readonly warned: number
    readonly fallbacks: string[]
  }
  /**
   * Make the Release manifest of a production build.
   *
   * @param config - The configuration file's path.
   * @param profile - The profile to use, or `null` when the file declares one.
   * @param basis - What the build began from.
   * @param outputs - The files it wrote that hold its modules and units.
   * @returns The manifest's text.
   */
  releaseManifest(
    config: string,
    profile: string | null,
    basis: BuildBasis,
    outputs: readonly ReleaseOutput[]
  ): string
  /**
   * List what a development build shows as source text.
   *
   * @param config - The configuration file's path.
   * @param profile - The profile to use, or `null` when the file declares one.
   * @returns One line per untranslated message and locale.
   */
  untranslated(config: string, profile: string | null): string[]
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
