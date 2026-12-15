/**
 * @license MIT
 * @author kazuya kawaguchi (a.k.a. kazupon)
 */

/**
 * The runtime an application's startup code uses.
 *
 * {@link createLocalizer} prepares a formatting context bound to one locale.
 * The first call loads the generated module of every locale the build
 * requested, so changing locale later never loads anything: an application
 * creates another Localizer and renders again. A load that fails is not
 * kept, so a later call loads again. A Localizer instantiates a
 * module that the Intlify build integration lowered, giving it a binding
 * whose `format` checks each call's values before it formats.
 *
 * A value a message cannot take, such as `undefined` for a name the call
 * gives, fails the expressions that read it. A Localizer either throws the
 * first such failure, or returns the text with the fallback value of each
 * failed expression, such as `{$count}`, and reports each failure.
 *
 * @module
 */

import { errors as built, locales as catalog } from 'virtual:intlify/locales'

import { bindingFor, IntlifyError } from './binding.ts'

import type { Binding, MessageError } from './binding.ts'
import type { LocaleModule } from 'virtual:intlify/locales'

export { IntlifyError, MessageError, slotValues } from './binding.ts'
export type { MessageErrorType, ParameterKind } from './binding.ts'

const { freeze } = Object

/**
 * What {@link createLocalizer} takes.
 */
export interface LocalizerOptions {
  /** The locale to bind, one of the locales the build requested. */
  readonly locale: string
  /**
   * What a call does when a value fails: `'throw'` throws the first
   * failure as a {@link MessageError} and returns no text; `'report'`
   * returns the text with the fallback value of each failed expression,
   * such as `{$count}`, after giving each failure to `onError`. Without
   * it, the build decides: `'throw'` on the development server and in the
   * tests run on it, and `'report'` in a production build.
   */
  readonly errors?: 'throw' | 'report'
  /**
   * What each reported failure is given to, synchronously, once the
   * call's text is established. It does not change `errors`. Without it,
   * each distinct failure is written to the console once.
   */
  readonly onError?: (error: MessageError) => void
}

/**
 * A formatting context bound to one locale.
 */
export interface Localizer {
  /** The bound locale. */
  readonly locale: string
  /**
   * Instantiate an application module that the Intlify build integration
   * lowered.
   *
   * @param application - The module's namespace, as `import * as app from './app'` gives it.
   * @returns The module's exports, bound to this Localizer's locale.
   */
  instantiate<T extends object>(application: T): T
}

type LoweredModule<T> = {
  readonly createApplication: (binding: Binding) => T
}

let loaded: Promise<ReadonlyMap<string, LocaleModule>> | undefined

/**
 * Create a Localizer bound to `options.locale`.
 *
 * @param options - The locale to bind.
 * @returns The Localizer, once every requested locale's module is loaded.
 */
export async function createLocalizer(options: LocalizerOptions): Promise<Localizer> {
  const errors = options.errors ?? built
  if (errors !== 'throw' && errors !== 'report') {
    throw new IntlifyError(`errors is ${JSON.stringify(errors)}; it takes 'throw' or 'report'`)
  }
  const onError = options.onError ?? reportOnce
  if (typeof onError !== 'function') {
    throw new IntlifyError('onError is not a function')
  }
  const modules = await loadAll()
  const module = modules.get(options.locale)
  if (module === undefined) {
    throw new IntlifyError(
      `the locale ${JSON.stringify(options.locale)} was not built; built: ${[...modules.keys()].join(', ')}`
    )
  }
  const binding = bindingFor(module, { errors, onError })
  return freeze({
    locale: module.locale,
    instantiate<T extends object>(application: T): T {
      const lowered = application as unknown as Partial<LoweredModule<T>>
      if (typeof lowered.createApplication !== 'function') {
        throw new IntlifyError(
          'the module was not lowered by the Intlify build integration; add intlify() from intlify/vite to the Vite plugins'
        )
      }
      return lowered.createApplication(binding)
    }
  })
}

// The failures the console has been given, by locale, use, type and parameter.
const reported = new Set<string>()

/**
 * Write `error` to the console, unless an equal failure already was: the same
 * use in a list fails the same way for every row.
 *
 * @param error - The failure.
 */
function reportOnce(error: MessageError): void {
  const key = JSON.stringify([error.locale, error.use, error.type, error.parameter])
  if (reported.has(key)) {
    return
  }
  reported.add(key)
  console.error(error)
}

function loadAll(): Promise<ReadonlyMap<string, LocaleModule>> {
  loaded ??= Promise.all(
    Object.entries(catalog).map(async ([locale, load]) => [locale, await load()] as const)
  ).then(
    entries => new Map(entries),
    (error: unknown) => {
      loaded = undefined
      throw error
    }
  )
  return loaded
}
