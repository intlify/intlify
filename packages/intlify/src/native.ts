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
 * One kind of warning.
 */
export interface WarningKind {
  /** Its code; or a sentence, for one that only the build reports. */
  readonly reason: string
  /** What the code means; none for a sentence. */
  readonly meaning?: string
  /** How to fix it; none for a sentence. */
  readonly fix?: string
  /** Each place it is reported at. */
  readonly places: readonly WarnedPlace[]
}

/**
 * One place a warning is reported at.
 */
export interface WarnedPlace {
  /** The path of its file below the project root, with `/` separators. */
  readonly path: string
  /** The line, from 1, or 0 for the whole file. */
  readonly line: number
  /** The column in characters, from 1, or 0 for the whole file. */
  readonly column: number
  /** The text there; empty for the whole file. */
  readonly text: string
  /** What the warning is about besides its place, if anything. */
  readonly about?: string
  /**
   * The place and all that is said of it without the line and the column,
   * which an edit elsewhere in the file moves.
   */
  readonly subject: string
}

/**
 * Some warnings of a project, to tell a reader of.
 */
export interface Telling {
  /** Those of the project, of which `intlify status` lists each that has a code. */
  readonly listed: readonly WarningKind[]
  /** Those of {@link Build.outsideWarnings}, which no command lists. */
  readonly outside: readonly WarningKind[]
  /** All the project has in the files of those `listed`, or none where they are all. */
  readonly beside: readonly WarningKind[]
  /** Whether they stop a production build. */
  readonly stops: boolean
  /**
   * How many of their places the reader was not told of before, or
   * `undefined` where they were told of none.
   */
  readonly news: number | undefined
  /** Whether a command stops too at what keeps the project from being built. */
  readonly stopsCommands: boolean
}

/**
 * What is said of some warnings.
 */
export interface WordedWarnings {
  /** It, without a prefix. */
  readonly text: string
  /**
   * Those it leaves out that no command lists: each kind with those of its
   * places. The next text is to say them.
   */
  readonly unsaid: WarningKind[]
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
  /** Whether a command stops too at what keeps one from being made. */
  readonly stopsCommands: boolean
  /**
   * What to say of what the author of the project put off, for one log entry:
   * how much there is, and how much is gone from the sources. Empty where there
   * is neither.
   */
  readonly deferred: string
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
 * The module that lists each requested locale's module, with what the build
 * reports and does not stop at.
 */
export interface CatalogModule {
  /** The module's code. */
  readonly code: string
  /** The build's warnings. */
  readonly warnings: WarningKind[]
  /**
   * What the build shows in another locale than the one requested, as the
   * configuration allows, for one log entry; empty where nothing is.
   */
  readonly fallbacks: string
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
 * What the modules of a project are made from: a build of the whole project,
 * prepared once for all of them.
 */
export interface Build {
  /**
   * Lower one source unit.
   *
   * @param path - The unit's path below the project root, with `/` separators.
   * @param code - The unit's code, which has to be what its file holds.
   * @returns Whether the module is a unit, and its lowered code when it uses an intrinsic.
   */
  transformUnit(path: string, code: string): TransformedUnit
  /**
   * Generate one locale's module.
   *
   * @param locale - A requested locale.
   * @returns The module's code. On a dev server, an untranslated message formats its source text.
   */
  localeModule(locale: string): string
  /**
   * Generate the module listing each locale's module, and list what the
   * build reports and does not stop at.
   *
   * @returns The module's code, the warnings, and what falls back.
   */
  catalogModule(): CatalogModule
  /**
   * Give as warnings what only the build tool finds: what each page it
   * serves besides `index.html` holds, but for the places its author put
   * off, and each module it bundles that no analysis reads.
   *
   * @param pages - The pages, by their path below the project root.
   * @param modules - The modules.
   * @returns The warnings, each of which stops a production build.
   */
  outsideWarnings(pages: readonly ServedPage[], modules: readonly UnreadModule[]): WarningKind[]
}

/**
 * A production build, made from the project as it was where the build began.
 */
export interface ProductionBuild extends Build {
  /**
   * List the warnings the build stops at.
   *
   * @returns Those that fail `intlify status --check`.
   */
  stopping(): WarningKind[]
  /**
   * List the warnings the build goes on with.
   *
   * @returns The others.
   */
  passing(): WarningKind[]
  /**
   * Say how much of the project its author put off, which the build ships as
   * it is written, and how much is gone from the sources, for one log entry.
   *
   * @returns How many places there are of each, and the commands for them; empty where there is neither.
   */
  deferred(): string
  /**
   * Find the pattern that excludes a file from the source units, as
   * {@link NativeBinding.excludedBy} does, in the configuration as the build
   * read it.
   *
   * @param path - The file's path below the project root, with `/` separators.
   * @returns The first pattern that does, or `null` when none does.
   */
  excludedBy(path: string): string | null
  /**
   * Read the project's files again. It throws, naming what changed, when they
   * are not as they were where the build began.
   */
  check(): void
  /**
   * Make the Release manifest of the build. It throws as {@link check} does.
   *
   * @param outputs - The files the build wrote that hold its modules and units.
   * @returns The manifest's text.
   */
  releaseManifest(outputs: readonly ReleaseOutput[]): string
}

/**
 * What a dev server serves the modules from while it runs: one build at a
 * time, prepared for the first module, and again for the next one once the
 * project changed. Each call that needs the build throws while the project
 * cannot be built.
 */
export interface DevelopmentBuild extends Build {
  /**
   * Have the next module made from a build prepared again, since a file of
   * the project changed.
   */
  changed(): void
  /**
   * Look whether a file of the project changed, as a watcher may tell of it
   * late or not at all, and do as {@link changed} does when one did.
   *
   * @returns Whether one did: each module made before is out of date then.
   */
  lookAgain(): boolean
  /**
   * Whether the build that serves the modules read a unit as it is given
   * now. Where it did not, {@link lookAgain} finds what changed.
   *
   * @param path - The unit's path below the project root, with `/` separators.
   * @param code - The unit's code.
   * @returns Whether it did, or none serves them yet.
   */
  holds(path: string, code: string): boolean
  /**
   * Lower one source unit as a script that is no module, which can import
   * nothing and so records nothing.
   *
   * @param path - The unit's path below the project root, with `/` separators.
   * @param code - The unit's code, which has to be what its file holds.
   * @returns What {@link Build.transformUnit} gives.
   */
  transformScript(path: string, code: string): TransformedUnit
  /**
   * Say what is shown as source text, for one log entry.
   *
   * @returns The untranslated messages, or the first of many, each with its
   *   locale, below how many there are and the command that writes them for
   *   translation; empty when there is none.
   */
  untranslated(): string
  /**
   * List the texts of what the project's author put off, for the check of a
   * page not to tell of them again.
   *
   * @returns The texts, as far as the project's files spell them, each with a U+0000 for what they do not, such as a value. Markup that goes on in a tag another string starts is there with the start of one too. While it cannot be built, those of its source units are of the last build.
   */
  deferredTexts(): string[]
  /**
   * List what the dev server warns of, which stops at none of it.
   *
   * @returns The warnings of the build, and those of the project alone while something keeps one from being made.
   */
  warnings(): ProjectWarnings
}

/**
 * The functions of the experimental N-API binding.
 */
export interface NativeBinding {
  /**
   * Begin a production build: prepare it from the project's files. One that
   * cannot begin says the project's warnings too, in the error it throws.
   *
   * @param config - The configuration file's path.
   * @param profile - The profile to use, or `null` when the file declares one.
   * @returns The build, which every module of it is made from.
   */
  buildStart(config: string, profile: string | null): ProductionBuild
  /**
   * Begin to serve a project. Nothing is read before a module is asked for.
   *
   * @param config - The configuration file's path.
   * @param profile - The profile to use, or `null` when the file declares one.
   * @returns What the dev server serves the modules from.
   */
  serverStart(config: string, profile: string | null): DevelopmentBuild
  /**
   * Word warnings for one log entry, or for the error of a build: how many
   * there are, then each kind, with what it means, how to fix it, and its
   * places, every line indented under the first. Where that is more than a
   * reader takes in, the first places of each kind, and the command that lists
   * the others.
   *
   * @param telling - The warnings.
   * @param config - The configuration file's path.
   * @param profile - The profile to use, or `null` when the file declares one.
   * @returns What is said of them.
   */
  warningsText(telling: Telling, config: string, profile: string | null): WordedWarnings
  /**
   * Find the pattern of the configuration that excludes a file from the
   * source units, as a test is, in the configuration as its file is now.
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
   * Generate the module of the locale services the locale modules share.
   *
   * @returns The module's code, the same for every project.
   */
  servicesModule(): string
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
