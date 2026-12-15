/**
 * @license MIT
 * @author kazuya kawaguchi (a.k.a. kazupon)
 */

/**
 * The binding a Localizer gives a lowered module, and the checks its
 * `format` runs before it formats.
 *
 * @module
 */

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
 * The kind of a message's parameter, which its source message fixes: a
 * number when the source formats it with `:number` or `:integer`, and text
 * otherwise.
 */
export type ParameterKind = 'text' | 'number'

/**
 * What a generated message function records the value failures of a call
 * through.
 */
export type FormatContext = {
  /**
   * Record the MF2 error `type` of an expression reading the parameter in
   * `slot`.
   */
  readonly fail: (type: string, slot: number) => void
}

/**
 * What a binding reads of a locale's generated module. Declared here rather
 * than taken from the virtual module, so the bundled declarations of
 * `intlify/runtime` do not import it.
 */
export type LocaleMessages = {
  /** Each message's canonical parameter names, in handle order. */
  readonly parameters: readonly (readonly string[])[]
  /** The kind of each of those parameters. */
  readonly kinds: readonly (readonly ParameterKind[])[]
  /** Each message's formatting function, in handle order. */
  readonly messages: readonly ((
    slots: readonly (string | number)[],
    context: FormatContext
  ) => string)[]
}

/**
 * What a lowered module formats with: a handle for each message, and a
 * `format` that checks each call's values before it formats.
 */
export type Binding = {
  /** Format the message of `handle` for use `use`, with `parameters`. */
  readonly format: (handle: object, use: number, parameters?: unknown) => string
  /** One handle for each message, in the order the module lists them. */
  readonly handles: readonly object[]
}

// Intrinsics taken once, so application code that changes the prototypes
// later cannot change how values are checked.
const { freeze, getOwnPropertyDescriptor, getPrototypeOf, prototype: objectPrototype } = Object
const { apply, ownKeys } = Reflect
const { isArray } = Array
const { isFinite: finite } = Number
// Applied with `Reflect.apply`, never through the value's prototype.
// oxlint-disable-next-line typescript/unbound-method
const charCodeAt = String.prototype.charCodeAt

/**
 * The binding a lowered module formats with in `module`'s locale: one handle
 * per message, which no other binding accepts, and a `format` that checks
 * each call's values against the message's parameter names and kinds first.
 *
 * @param module - The locale's generated module.
 * @returns The frozen binding.
 */
export function bindingFor(module: LocaleMessages): Binding {
  const handles = freeze(module.messages.map(() => freeze({})))
  const indexes = new WeakMap<object, number>(handles.map((handle, index) => [handle, index]))
  const format = (handle: object, use: number, parameters?: unknown): string => {
    const index = indexes.get(handle)
    if (index === undefined) {
      throw new IntlifyError(`use ${use}: the handle is not one of this Localizer's`)
    }
    const names = module.parameters[index]
    const slots = slotValues(names, module.kinds[index], parameters, use)
    // Every value is checked, so what a message records is the platform
    // refusing a locale service.
    const context: FormatContext = freeze({
      fail(type: string, slot: number): never {
        throw new IntlifyError(`use ${use}: ${names[slot]} could not be formatted (${type})`)
      }
    })
    return module.messages[index](slots, context)
  }
  return freeze({ format, handles })
}

/**
 * Check a call's values against its message's parameter names and kinds, and
 * give them in slot order. A text parameter takes a string, and a number
 * parameter a finite number; nothing is converted.
 *
 * @param names - The message's canonical parameter names, in slot order.
 * @param kinds - The kind of each name.
 * @param parameters - The call's parameter object, absent for none.
 * @param use - The use's number, for the error.
 * @returns The values, in slot order.
 */
export function slotValues(
  names: readonly string[],
  kinds: readonly ParameterKind[],
  parameters: unknown,
  use: number
): (string | number)[] {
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
  return names.map((name, slot) => {
    const value = values.get(name)
    if (kinds[slot] === 'number') {
      if (typeof value !== 'number' || !finite(value)) {
        return fail(`the value of ${name} is not a finite number`)
      }
      return value
    }
    if (typeof value === 'number') {
      return fail(
        `the value of ${name} is a number, but the message takes text; write {$${name} :number} in the message to pass a number`
      )
    }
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
