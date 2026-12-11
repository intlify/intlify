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
 * @module
 */

import { locales as catalog } from 'virtual:intlify/locales'

import type { LocaleModule } from 'virtual:intlify/locales'

/**
 * The thrown error of every Intlify runtime failure.
 */
export class IntlifyError extends Error {
  /**
   * Create the error.
   *
   * @param message - What failed.
   */
  constructor(message: string) {
    super(message)
    this.name = 'IntlifyError'
  }
}

/**
 * What {@link createLocalizer} takes.
 */
export interface LocalizerOptions {
  /** The locale to bind, one of the locales the build requested. */
  readonly locale: string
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

type Binding = {
  readonly format: (handle: object, use: number, parameters?: unknown) => string
  readonly handles: readonly object[]
}

type LoweredModule<T> = {
  readonly createApplication: (binding: Binding) => T
}

// Intrinsics taken once, so application code that changes the prototypes
// later cannot change how values are checked.
const { freeze, getOwnPropertyDescriptor, getPrototypeOf, prototype: objectPrototype } = Object
const { apply, ownKeys } = Reflect
const { isArray } = Array
// Applied with `Reflect.apply`, never through the value's prototype.
// oxlint-disable-next-line typescript/unbound-method
const charCodeAt = String.prototype.charCodeAt

let loaded: Promise<ReadonlyMap<string, LocaleModule>> | undefined

/**
 * Create a Localizer bound to `options.locale`.
 *
 * @param options - The locale to bind.
 * @returns The Localizer, once every requested locale's module is loaded.
 */
export async function createLocalizer(options: LocalizerOptions): Promise<Localizer> {
  const modules = await loadAll()
  const module = modules.get(options.locale)
  if (module === undefined) {
    throw new IntlifyError(
      `the locale ${JSON.stringify(options.locale)} was not built; built: ${[...modules.keys()].join(', ')}`
    )
  }
  const handles = freeze(module.messages.map(() => freeze({})))
  const indexes = new WeakMap<object, number>(handles.map((handle, index) => [handle, index]))
  const format = (handle: object, use: number, parameters?: unknown): string => {
    const index = indexes.get(handle)
    if (index === undefined) {
      throw new IntlifyError(`use ${use}: the handle is not one of this Localizer's`)
    }
    const slots = textSlots(module.parameters[index], parameters, use)
    return module.messages[index](slots)
  }
  const binding: Binding = freeze({ format, handles })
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

/**
 * Check a call's values against its message's parameter names and give them
 * in slot order.
 *
 * @param names - The message's canonical parameter names, in slot order.
 * @param parameters - The call's parameter object, absent for none.
 * @param use - The use's number, for the error.
 * @returns The values, in slot order.
 */
export function textSlots(names: readonly string[], parameters: unknown, use: number): string[] {
  const fail = (reason: string): never => {
    throw new IntlifyError(`use ${use}: ${reason}`)
  }
  if (parameters === undefined) {
    if (names.length > 0) {
      fail(`the value of ${names[0]} is missing`)
    }
    return []
  }
  if (parameters === null || typeof parameters !== 'object' || isArray(parameters)) {
    return fail('the parameters are not a plain object')
  }
  const prototype = getPrototypeOf(parameters)
  if (prototype !== objectPrototype && prototype !== null) {
    fail('the parameters are not a plain object')
  }
  const values = new Map<string, unknown>()
  for (const key of ownKeys(parameters)) {
    if (typeof key !== 'string') {
      fail('a parameter name is a symbol')
    }
    const descriptor = getOwnPropertyDescriptor(parameters, key)
    if (descriptor === undefined || !('value' in descriptor)) {
      fail(`the parameter ${String(key)} is an accessor, not a value`)
    }
    values.set(key as string, descriptor?.value)
  }
  for (const name of names) {
    if (!values.has(name)) {
      fail(`the value of ${name} is missing`)
    }
  }
  for (const key of values.keys()) {
    if (!names.includes(key)) {
      fail(`${key} is not a parameter of this message`)
    }
  }
  return names.map(name => {
    const value = values.get(name)
    if (typeof value !== 'string') {
      return fail(`the value of ${name} is not a string`)
    }
    if (!wellFormed(value)) {
      fail(`the value of ${name} holds an unpaired surrogate`)
    }
    return value
  })
}

function wellFormed(value: string): boolean {
  for (let index = 0; index < value.length; index++) {
    const unit = apply(charCodeAt, value, [index]) as number
    if (unit >= 0xd800 && unit <= 0xdbff) {
      const next = index + 1 < value.length ? (apply(charCodeAt, value, [index + 1]) as number) : 0
      if (next < 0xdc00 || next > 0xdfff) {
        return false
      }
      index++
    } else if (unit >= 0xdc00 && unit <= 0xdfff) {
      return false
    }
  }
  return true
}
