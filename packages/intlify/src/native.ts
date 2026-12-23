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
 * of the build after {@link NativeBinding.buildStart} passes it back, and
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
 * One kind of warning.
 */
export interface WarningKind {
  /**
   * Its code with what it means, and how to fix it, each on a line of its
   * own; or a sentence, for one the build reports without a code.
   */
  readonly said: string
  /** Each place it is reported at. */
  readonly places: readonly WarnedPlace[]
}

/**
 * One place a warning is reported at.
 */
export interface WarnedPlace {
  /** The place, with the text there. */
  readonly shown: string
  /** The same without the line and the column, which an edit elsewhere in the file moves. */
  readonly subject: string
}

/**
 * How a production build begins: what it read, and what it warns of.
 */
export interface BuildStart {
  /** What the build read, which each later call of the build passes back. */
  readonly basis: BuildBasis
  /** The warnings a production build stops at: those that fail `intlify status --check`. */
  readonly stopping: WarningKind[]
  /** The warnings it goes on with. */
  readonly passing: WarningKind[]
}

/**
 * What a dev server warns of.
 */
export interface ProjectWarnings {
  /** The warnings. */
  readonly kinds: WarningKind[]
  /**
   * Whether they are all of a development build. While something keeps one
   * from being made, only those of the project are known, and none of how a
   * translation formats a parameter.
   */
  readonly whole: boolean
}

/**
 * A page the build tool serves besides the project's `index.html`.
 */
export interface ServedPage {
  /** Its path below the project root, with `/` separators. */
  readonly path: string
  /** Its HTML, as the build tool read it. */
  readonly html: string
}

/**
 * A module the build bundles that no analysis reads.
 */
export interface UnreadModule {
  /** Its path below the project root, with `/` separators, as it is imported. */
  readonly path: string
  /** The path of its file, when that is another, such as one in other letters' case. */
  readonly file?: string
  /** The pattern of the configuration that excludes it from the source units, when one does. */
  readonly pattern?: string
}

/**
 * The files a source unit names, each as it is written.
 */
export interface FilesNamed {
  /** The specifiers of its imports and of its exports from other modules, but where only types are taken. */
  readonly imports: readonly string[]
  /** The URLs it resolves against its own, as `new URL('./worker.ts', import.meta.url)` does. */
  readonly urls: readonly string[]
}

/**
 * What the build makes of one module.
 */
export interface TransformedUnit {
  /** Whether the module is a source unit of the project, which the analysis read. */
  readonly unit: boolean
  /** Its lowered code; none for a unit that uses no intrinsic, and for a module that is no unit. */
  readonly code?: string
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
   * what it read and what it warns of. A build that cannot begin says the
   * project's warnings too, in the error it throws.
   *
   * @param config - The configuration file's path.
   * @param profile - The profile to use, or `null` when the file declares one.
   * @returns The basis each later call of the build passes, and the project's warnings.
   */
  buildStart(config: string, profile: string | null): BuildStart
  /**
   * List what a dev server warns of, which stops at none of it.
   *
   * @param config - The configuration file's path.
   * @param profile - The profile to use, or `null` when the file declares one.
   * @returns The warnings of a development build, and those of the project alone while something keeps one from being made.
   */
  projectWarnings(config: string, profile: string | null): ProjectWarnings
  /**
   * Word as warnings what only the build tool finds: what each page it
   * serves besides `index.html` holds, and each module it bundles that no
   * analysis reads.
   *
   * @param pages - The pages, by their path below the project root.
   * @param modules - The modules.
   * @returns The warnings, each of which stops a production build.
   */
  outsideWarnings(pages: readonly ServedPage[], modules: readonly UnreadModule[]): WarningKind[]
  /**
   * Find the pattern of the configuration that excludes a file from the
   * source units, as a test is.
   *
   * @param config - The configuration file's path.
   * @param profile - The profile to use, or `null` when the file declares one.
   * @param path - The file's path below the project root, with `/` separators.
   * @returns The first pattern that does, or `null` when none does.
   */
  excludedBy(config: string, profile: string | null, path: string): string | null
  /**
   * Read which files a source unit names, by its imports and by URLs.
   *
   * @param path - The unit's path below the project root, with `/` separators.
   * @param code - What its file holds.
   * @returns The files, none for a module that is no unit or does not parse.
   */
  filesNamed(path: string, code: string): FilesNamed
  /**
   * Lower one source unit.
   *
   * @param config - The configuration file's path.
   * @param profile - The profile to use, or `null` when the file declares one.
   * @param path - The unit's path below the project root, with `/` separators.
   * @param code - The unit's current code.
   * @param development - Whether this is a development build.
   * @param basis - What the production build began from.
   * @returns Whether the module is a unit, and its lowered code when it uses an intrinsic.
   */
  transformUnit(
    config: string,
    profile: string | null,
    path: string,
    code: string,
    development: boolean,
    basis?: BuildBasis
  ): TransformedUnit
  /**
   * Lower one source unit in development, as a script that is no module,
   * which can import nothing and so records nothing.
   *
   * @param config - The configuration file's path.
   * @param profile - The profile to use, or `null` when the file declares one.
   * @param path - The unit's path below the project root, with `/` separators.
   * @param code - The unit's current code.
   * @returns What {@link NativeBinding.transformUnit} gives.
   */
  transformScript(
    config: string,
    profile: string | null,
    path: string,
    code: string
  ): TransformedUnit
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
   * @returns The module's code, the warnings, and one line for each requested locale that shows messages in another.
   */
  catalogModule(
    config: string,
    profile: string | null,
    development: boolean,
    basis?: BuildBasis
  ): {
    readonly code: string
    readonly warnings: WarningKind[]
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
   * Write a command a reader of the build tool's output may run, with the
   * options that make it read the same configuration file and profile from
   * the directory the build tool runs in.
   *
   * @param words - The words after `intlify`, such as `registry update`.
   * @param config - The configuration file's path.
   * @param profile - The profile to use, or `null` when the file declares one.
   * @returns The command as one line for a shell.
   */
  commandHere(words: string, config: string, profile: string | null): string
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
