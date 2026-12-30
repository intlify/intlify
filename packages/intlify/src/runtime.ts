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
 * not kept, so a later call loads again. Formatting never loads anything.
 *
 * A Localizer instantiates a module that the Intlify build integration
 * lowered: it keeps one instance for each module, calls the module's
 * factory as a plain function with a binding whose `format` checks each
 * call's values before it formats, and gives the instance every export of
 * the module, those the factory returns and the module's own. A lowered
 * module reads a name it imports from another unit from that unit's
 * instance for the same Localizer, through the binding.
 *
 * The modules of a production build carry the build's link identity: the
 * catalog, each locale module, and each lowered unit, whose factory asks the
 * binding to admit it before it reads a handle. A Localizer refuses a
 * locale module or a unit of another build, whose handles may number other
 * messages, rather than format with it, and a unit whose factory asks
 * nothing, as one lowered before units said their build. A refused locale
 * module is a load that failed. The dev server's modules carry no identity,
 * and nothing is checked.
 *
 * A value a message cannot take, such as `undefined` for a name the call
 * gives, fails the expressions that read it. A Localizer either throws the
 * first such failure, or returns the text with the fallback value of each
 * failed expression, such as `{$count}`, and reports each failure.
 *
 * @module
 */

import { errors as built, locales as catalog, release } from 'virtual:intlify/locales'

import { bindingFor, IntlifyError } from './binding.ts'

import type { Binding, MessageError } from './binding.ts'
import type { LocaleModule } from 'virtual:intlify/locales'

export { IntlifyError, MessageError, slotValues } from './binding.ts'
export type { MessageErrorType, ParameterKind } from './binding.ts'

const { defineProperties, defineProperty, freeze, getOwnPropertyDescriptors, hasOwn, keys } = Object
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
   * The instance of an application module for this Localizer: made the
   * first time, and the same one after that.
   *
   * @param application - The module's namespace, as `import * as app from './app'` gives it.
   * @returns Every export of the module, those that need a Localizer bound to this Localizer's locale.
   */
  instantiate<T extends object>(application: T): T
}

/** The name a lowered module exports its factory by, which no application writes. */
const FACTORY = '__intlifyFactory'

/**
 * What a lowered module's factory receives: the formatting binding, the
 * instance of another unit's module for the same Localizer, and, for a
 * unit of a production build, what admits the unit.
 */
type ApplicationBinding = Binding & {
  readonly instanceOf: (namespace: object) => object
  readonly admit: (identity: unknown, unit: unknown) => void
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
  // Each module's instance for this Localizer.
  const instances = new WeakMap<object, object>()
  const instanceOf = (namespace: object): object => {
    let instance = instances.get(namespace)
    if (instance === undefined) {
      instance = {}
      // Kept before the factory runs, so that a module whose imports lead
      // back here finds this instance rather than making another, and
      // dropped when the factory fails, so that the module is never taken
      // as made.
      instances.set(namespace, instance)
      try {
        fill(instance, namespace, binding)
      } catch (error) {
        instances.delete(namespace)
        throw error
      }
    }
    return instance
  }
  const binding: ApplicationBinding = freeze({
    ...bindingFor(module, { errors, onError }, timeZone),
    instanceOf,
    admit
  })
  return freeze({
    locale: module.locale,
    timeZone,
    instantiate<T extends object>(application: T): T {
      if (typeof application !== 'object' || application === null) {
        throw new IntlifyError(
          "instantiate takes a module's namespace, as `import * as app from './app'` gives it"
        )
      }
      return instanceOf(application) as T
    }
  })
}

/**
 * Admit a lowered unit of a production build, which says the link identity
 * of the build that lowered it before it reads a handle.
 *
 * @param identity - The unit's link identity.
 * @param unit - The unit's path below the project root.
 * @throws {IntlifyError} When the unit is from another build than the
 *   catalog.
 */
function admit(identity: unknown, unit: unknown): void {
  if (identity !== release) {
    throw anotherBuild(`the module ${String(unit)}`, identity)
  }
}

/**
 * The failure of a module from another build than the catalog's, which
 * names the module and both identities, for a reader to find each build's
 * Release manifest by them.
 *
 * @param module - What names the module.
 * @param carried - The identity the module carries.
 * @returns The failure.
 */
function anotherBuild(module: string, carried: unknown): IntlifyError {
  const shown = (identity: unknown): string => (typeof identity === 'string' ? identity : 'none')
  return new IntlifyError(
    `${module} is from another build: it carries ${shown(carried)}, and this build ${shown(release)}; serve every file from one build`
  )
}

/**
 * Give `instance` every export of the module `namespace`: the module's own,
 * read as the module holds them now, and those its factory returns for
 * `binding`, each in place of one of its name. The factory is called as a
 * plain function, so `this` in it is `undefined`, as at a module's top level.
 *
 * @param instance - The instance to fill.
 * @param namespace - The module's namespace.
 * @param binding - What the factory receives.
 */
function fill(instance: object, namespace: object, binding: ApplicationBinding): void {
  const exports = namespace as Readonly<Record<string, unknown>>
  for (const key of keys(namespace)) {
    if (key !== FACTORY) {
      // Configurable, for what the factory returns to take its place: where an
      // export moved there, `export *` may give the module another of its name.
      const get = (): unknown => exports[key]
      defineProperty(instance, key, { configurable: true, enumerable: true, get })
    }
  }
  const factory = exports[FACTORY]
  if (typeof factory === 'function') {
    // A production build's factory admits its build before it reads a
    // handle; one that asks nothing was lowered without saying its build.
    let admitted = release === null
    const asked: ApplicationBinding = freeze({
      ...binding,
      admit(identity: unknown, unit: unknown) {
        binding.admit(identity, unit)
        admitted = true
      }
    })
    const made: object = apply(factory, undefined, [asked])
    if (!admitted) {
      throw anotherBuild('a module of the application', undefined)
    }
    defineProperties(instance, getOwnPropertyDescriptors(made))
  }
  freeze(instance)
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
    module = catalog[locale]()
      .then(admitted)
      .then(undefined, (error: unknown) => {
        loads.delete(locale)
        throw error
      })
    loads.set(locale, module)
  }
  return module
}

/**
 * `module`, when it is of the catalog's build.
 *
 * @param module - A loaded locale module.
 * @returns The module.
 * @throws {IntlifyError} When it is of another build.
 */
function admitted(module: LocaleModule): LocaleModule {
  if (release !== null && module.release !== release) {
    throw anotherBuild(`the module of the locale ${JSON.stringify(module.locale)}`, module.release)
  }
  return module
}
