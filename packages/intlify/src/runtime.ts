/**
 * @license MIT
 * @author kazuya kawaguchi (a.k.a. kazupon)
 */

/**
 * The runtime an application's startup code uses.
 *
 * {@link createLocalizer} prepares a formatting context bound to one locale.
 * It loads the generated module of that locale only, the first time a
 * Localizer binds it; a later Localizer for the same locale reuses the
 * module, so changing back to a locale loads nothing. A load that fails is
 * not kept, so a later call loads again. Formatting never loads anything. A
 * Localizer instantiates a module that the Intlify build integration
 * lowered, giving it a binding whose `format` checks each call's values
 * before it formats.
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

const { freeze, hasOwn, keys } = Object
const { apply } = Reflect
const DateTimeFormat = Intl.DateTimeFormat
// Applied with `Reflect.apply`, never through the format.
// oxlint-disable-next-line typescript/unbound-method
const resolvedOf = DateTimeFormat.prototype.resolvedOptions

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
  /**
   * The time zone instants are shown in, unless a message names one: an
   * IANA time zone name such as `Asia/Tokyo`, `UTC`, or an offset such as
   * `+09:00`. Without it, the executing environment's time zone, read once
   * when the Localizer is created. A time zone `Intl` does not accept fails
   * the creation.
   */
  readonly timeZone?: string
}

/**
 * A formatting context bound to one locale and one time zone.
 */
export interface Localizer {
  /** The bound locale. */
  readonly locale: string
  /** The time zone instants are shown in, unless a message names one. */
  readonly timeZone: string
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

// The load of each locale's module, once a Localizer asked for it. A load
// that fails is removed, so a later Localizer loads again.
const loads = new Map<string, Promise<LocaleModule>>()

/**
 * Create a Localizer bound to `options.locale`.
 *
 * @param options - The locale to bind.
 * @returns The Localizer, once its locale's module is loaded.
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
  const module = await load(options.locale)
  const timeZone = timeZoneOf(options.timeZone)
  const binding = bindingFor(module, { errors, onError }, timeZone)
  return freeze({
    locale: module.locale,
    timeZone,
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

/**
 * The time zone a Localizer binds: `given`, checked with `Intl`, or the
 * executing environment's.
 *
 * @param given - The time zone the application gave, if any.
 * @returns The time zone, as `Intl` resolves it.
 * @throws {IntlifyError} When `Intl` does not accept `given`.
 */
function timeZoneOf(given: unknown): string {
  if (given !== undefined && typeof given !== 'string') {
    throw new IntlifyError('timeZone is not a string')
  }
  let format: Intl.DateTimeFormat
  try {
    format =
      given === undefined ? new DateTimeFormat() : new DateTimeFormat('en', { timeZone: given })
  } catch {
    throw new IntlifyError(`the time zone ${JSON.stringify(given)} is not one Intl accepts`)
  }
  return (apply(resolvedOf, format, []) as Intl.ResolvedDateTimeFormatOptions).timeZone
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

/**
 * Load the generated module of `locale`, or reuse the load an earlier call
 * started.
 *
 * @param locale - The locale a Localizer is to bind.
 * @returns The module, once it is loaded.
 * @throws {IntlifyError} When the build did not request `locale`.
 */
function load(locale: unknown): Promise<LocaleModule> {
  // Only the catalog's own names are locales: `constructor` and the like
  // are not.
  if (typeof locale !== 'string' || !hasOwn(catalog, locale)) {
    throw new IntlifyError(
      `the locale ${JSON.stringify(locale)} was not built; built: ${keys(catalog).join(', ')}`
    )
  }
  let module = loads.get(locale)
  if (module === undefined) {
    module = catalog[locale]().then(undefined, (error: unknown) => {
      loads.delete(locale)
      throw error
    })
    loads.set(locale, module)
  }
  return module
}
