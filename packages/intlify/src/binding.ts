/**
 * @license MIT
 * @author kazuya kawaguchi (a.k.a. kazupon)
 */

/**
 * The binding a Localizer gives a lowered module, the checks its `format`
 * and `nodes` run before they format, and the assembly of a message's
 * parts into DOM nodes.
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
 * The MF2 error type of a value failure: a parameter given no value, a
 * value of another kind than its parameter takes, an option value the
 * option does not take, a selector whose value failed, or a locale service
 * the platform does not provide.
 */
export type MessageErrorType =
  | 'unresolved-variable'
  | 'bad-operand'
  | 'bad-option'
  | 'bad-selector'
  | 'unsupported-operation'

/**
 * A value failure: the MF2 error of one expression of a call, which
 * resolved to its fallback value, such as `{$count}`. It names the
 * parameter whose value failed, never the value.
 */
export class MessageError extends IntlifyError {
  /** The MF2 error type. */
  readonly type: MessageErrorType
  /** The parameter whose value failed, or `''` for a literal, which names none. */
  readonly parameter: string
  /** The locale of the Localizer that formatted the call. */
  readonly locale: string
  /** The number of the use that made the call. */
  readonly use: number

  /**
   * Create the error.
   *
   * @param type - The MF2 error type.
   * @param parameter - The parameter whose value failed.
   * @param locale - The Localizer's locale.
   * @param use - The use's number.
   * @param reason - What failed, naming the parameter.
   */
  constructor(
    type: MessageErrorType,
    parameter: string,
    locale: string,
    use: number,
    reason: string
  ) {
    super(`use ${use}: ${reason} (${type})`)
    this.name = 'MessageError'
    this.type = type
    this.parameter = parameter
    this.locale = locale
    this.use = use
  }
}

/**
 * The kind of a message's parameter, which its source message fixes by the
 * function it applies: a number for `:number`, `:integer`, `:percent`,
 * `:offset`, and `:currency` with a currency, text for `:string`, an amount
 * for `:currency` without one, a date, a time, or both for `:date`,
 * `:time`, and `:datetime`, and text or a number, which the message formats
 * by its type, when it applies none.
 */
export type ParameterKind = 'text' | 'number' | 'text-or-number' | 'amount' | 'date-time'

/**
 * An amount as the binding gives it to a generated message function: the
 * call's number and its currency code in capitals, frozen, without a
 * prototype.
 */
export type AmountValue = {
  /** The number. */
  readonly value: number
  /** The currency code, in capitals. */
  readonly currency: string
}

/**
 * A date, a time, or both as the binding gives it to a generated message
 * function, frozen, without a prototype: an instant (`kind` 0) at `ms`
 * milliseconds since the epoch, with the time zone it carries, if any; or a
 * floating date-time (1), date (2), or time (3), whose `ms` are its fields
 * read as UTC.
 */
export type DateTimeValue = {
  /** 0 for an instant, 1 for a date-time, 2 for a date, and 3 for a time. */
  readonly kind: 0 | 1 | 2 | 3
  /** The milliseconds, as `kind` says. */
  readonly ms: number
  /** An instant's own time zone, or `undefined`. */
  readonly zone: string | undefined
}

/**
 * A call's value as a generated message function takes it: a string, a
 * finite number, an amount, or a Date-time of its parameter's kind,
 * `undefined` when the call gave the parameter no value, or `null` when it
 * gave a value of another kind.
 */
export type SlotValue = string | number | AmountValue | DateTimeValue | null | undefined

/**
 * What a generated message function records the value failures of a call
 * through.
 */
export type FormatContext = {
  /**
   * Record the MF2 error `type` of an expression reading the parameter in
   * `slot`, or reading a literal when `slot` is `-1`.
   */
  readonly fail: (type: MessageErrorType, slot: number) => void
  /** The time zone instants are shown in, unless a message names one. */
  readonly timeZone: string
}

/**
 * One part of a message, as a generated parts function gives it: a literal
 * text run or a formatted or fallback value, with its isolating characters,
 * as a string; or markup, as its form (`0` open, `1` close, `2`
 * standalone), its name, and its options, if any, as each name followed by
 * its value, `undefined` for an option whose value failed.
 */
export type MessagePart =
  | string
  | readonly [0 | 1 | 2, string, (readonly (string | number | undefined)[])?]

/**
 * What a binding reads of a locale's generated module. Declared here rather
 * than taken from the virtual module, so the bundled declarations of
 * `intlify/runtime` do not import it.
 */
export type LocaleMessages = {
  /** The locale the module formats in. */
  readonly locale: string
  /** Each message's canonical parameter names, in handle order. */
  readonly parameters: readonly (readonly string[])[]
  /** The kind of each of those parameters. */
  readonly kinds: readonly (readonly ParameterKind[])[]
  /**
   * Each message's text function, in handle order, or `null` for a message
   * no use formats to text.
   */
  readonly messages: readonly (
    | ((slots: readonly SlotValue[], context: FormatContext) => string)
    | null
  )[]
  /**
   * Each message's parts function, in handle order, or `null` for a message
   * no use assembles into DOM nodes; absent when no use assembles any.
   */
  readonly parts?: readonly (
    | ((slots: readonly SlotValue[], context: FormatContext) => readonly MessagePart[])
    | null
  )[]
  /**
   * The markup names of each assembled message's source, which a use's
   * elements are read under, or `null`; absent with `parts`.
   */
  readonly markup?: readonly (readonly string[] | null)[]
}

/**
 * What a binding does when a call's value fails.
 */
export type FailurePolicy = {
  /**
   * `'throw'` throws the call's first value failure and returns no text;
   * `'report'` returns the text with each failed expression's fallback
   * value, after giving each failure to `onError`.
   */
  readonly errors: 'throw' | 'report'
  /** What each reported failure is given to, in the order it was recorded. */
  readonly onError: (error: MessageError) => void
}

/**
 * What a lowered module formats with: a handle for each message, a `format`
 * that checks each call's values before it formats, and a `nodes` that
 * does the same and assembles the parts into DOM nodes.
 */
export type Binding = {
  /** Format the message of `handle` for use `use`, with `parameters`. */
  readonly format: (handle: object, use: number, parameters?: unknown) => string
  /**
   * Format the message of `handle` for use `use` to parts, with
   * `parameters`, and assemble them with the functions `elements` gives
   * for its markup names.
   */
  readonly nodes: (
    handle: object,
    use: number,
    elements: unknown,
    parameters?: unknown
  ) => DocumentFragment
  /** One handle for each message, in the order the module lists them. */
  readonly handles: readonly object[]
}

// Intrinsics taken once, so application code that changes the prototypes
// later cannot change how values are checked.
const {
  create,
  freeze,
  getOwnPropertyDescriptor,
  getPrototypeOf,
  prototype: objectPrototype
} = Object
const { apply, ownKeys } = Reflect
const { isArray } = Array
const { isFinite: finite } = Number
const { fromCharCode } = String
// Applied with `Reflect.apply`, never through the value's prototype.
// oxlint-disable-next-line typescript/unbound-method
const charCodeAt = String.prototype.charCodeAt
const { floor } = Math
// Applied with `Reflect.apply`; it throws for anything but a `Date`.
// oxlint-disable-next-line typescript/unbound-method
const getTime = Date.prototype.getTime
// oxlint-disable-next-line typescript/unbound-method
const functionSource = Function.prototype.toString
// oxlint-disable-next-line typescript/unbound-method
const regExpExec = RegExp.prototype.exec
/** How the engine writes a function of its own: a body of `[native code]` alone. */
const nativeSource = /^function (?:get )?[\w$]*\(\) \{\s*\[native code\]\s*\}$/

/**
 * Whether `value` is a function of the engine's own, as its source, which
 * the engine writes, says: a body of `[native code]` alone, which a library
 * cannot write.
 *
 * @param value - The value.
 * @returns Whether it is.
 */
function isNative(value: unknown): boolean {
  return (
    typeof value === 'function' &&
    apply(regExpExec, nativeSource, [apply(functionSource, value, [])]) !== null
  )
}

/** How each of the engine's own Temporal types is read, for those it can be. */
type TemporalReaders = {
  readonly instant?: (value: object) => number
  readonly zoned?: (value: object) => readonly [number, string]
  readonly dateTime?: (value: object) => number
  readonly date?: (value: object) => number
  readonly time?: (value: object) => number
}

const temporal = temporalReaders()

/**
 * Readers for the engine's own Temporal types, made of their getters and
 * methods as the binding loads: one for each type whose constructor and
 * every member its reader needs are the engine's own, as [`isNative`] finds
 * them, so a type that is missing, that a library installed or changed, or
 * that lacks a member leaves the others readable.
 * Finding them never fails the load: a `Temporal` that throws as it is read
 * is none. Each reader throws for a value of another type, without running
 * its code.
 *
 * @returns The readers, or `undefined` when the engine has no Temporal.
 */
function temporalReaders(): TemporalReaders | undefined {
  let global: Readonly<Record<string, unknown>>
  try {
    const found = (globalThis as { readonly Temporal?: unknown }).Temporal
    if (found === undefined || found === null || typeof found !== 'object') {
      return undefined
    }
    global = found as Readonly<Record<string, unknown>>
  } catch {
    return undefined
  }
  const prototypeOf = (type: string): object => {
    const constructor = global[type]
    if (!isNative(constructor)) {
      throw new IntlifyError(`Temporal.${type} is not the engine's own`)
    }
    return (constructor as { readonly prototype: object }).prototype
  }
  const getter = (type: string, name: string): ((value: object) => unknown) => {
    // Applied with `Reflect.apply`, never through the value.
    // oxlint-disable-next-line typescript/unbound-method
    const read = getOwnPropertyDescriptor(prototypeOf(type), name)?.get
    if (read === undefined || !isNative(read)) {
      throw new IntlifyError(`Temporal.${type} has no ${name} of the engine's own`)
    }
    return (value: object) => apply(read, value, [])
  }
  const method = (type: string, name: string): ((value: object, ...rest: unknown[]) => object) => {
    const call = getOwnPropertyDescriptor(prototypeOf(type), name)?.value as unknown
    if (typeof call !== 'function' || !isNative(call)) {
      throw new IntlifyError(`Temporal.${type} has no ${name} of the engine's own`)
    }
    return (value: object, ...rest: unknown[]) => apply(call, value, rest) as object
  }
  const fields = (type: string, names: string[]): ((value: object) => number[]) => {
    const reads = names.map(name => getter(type, name))
    return (value: object) => reads.map(read => read(value) as number)
  }
  // Each reader is made on its own, and one that cannot be is left out.
  const made = <T>(make: () => T): T | undefined => {
    try {
      return make()
    } catch {
      return undefined
    }
  }
  return freeze({
    instant: made(() => {
      const ms = getter('Instant', 'epochMilliseconds')
      return (value: object) => ms(value) as number
    }),
    zoned: made(() => {
      const ms = getter('ZonedDateTime', 'epochMilliseconds')
      const id = getter('ZonedDateTime', 'timeZoneId')
      return (value: object) => [ms(value) as number, id(value) as string] as const
    }),
    dateTime: made(() => {
      const iso = method('PlainDateTime', 'withCalendar')
      const read = fields('PlainDateTime', [
        'year',
        'month',
        'day',
        'hour',
        'minute',
        'second',
        'millisecond'
      ])
      return (value: object) => {
        const [y, m, d, h, mi, s, ms] = read(iso(value, 'iso8601'))
        return utcMs(y, m, d, h, mi, s, ms)
      }
    }),
    date: made(() => {
      const iso = method('PlainDate', 'withCalendar')
      const read = fields('PlainDate', ['year', 'month', 'day'])
      return (value: object) => {
        const [y, m, d] = read(iso(value, 'iso8601'))
        return utcMs(y, m, d, 0, 0, 0, 0)
      }
    }),
    time: made(() => {
      const read = fields('PlainTime', ['hour', 'minute', 'second', 'millisecond'])
      return (value: object) => {
        const [h, mi, s, ms] = read(value)
        return utcMs(1970, 1, 1, h, mi, s, ms)
      }
    })
  })
}

/** What assembling nodes uses of the engine's DOM. */
type DomMethods = {
  readonly fragment: () => DocumentFragment
  readonly text: (value: string) => Node
  readonly append: (parent: Node, child: Node) => void
  readonly isElement: (value: unknown) => boolean
}

const dom = domMethods()

/**
 * The methods of the engine's DOM that assembly uses, taken as the binding
 * loads, so application code that changes them later cannot change how
 * nodes are assembled, or `undefined` when the engine has no DOM.
 *
 * @returns The methods, or `undefined`.
 */
function domMethods(): DomMethods | undefined {
  const found = globalThis as {
    readonly document?: unknown
    readonly Node?: unknown
    readonly Document?: unknown
  }
  const { document: page, Node: node, Document: document } = found
  if (
    typeof node !== 'function' ||
    typeof document !== 'function' ||
    page === null ||
    typeof page !== 'object'
  ) {
    return undefined
  }
  const nodePrototype = (node as { readonly prototype: object }).prototype
  const documentPrototype = (document as { readonly prototype: object }).prototype
  const member = (prototype: object, name: string): ((...rest: unknown[]) => unknown) =>
    getOwnPropertyDescriptor(prototype, name)?.value as (...rest: unknown[]) => unknown
  // The getter checks that its receiver is a node, of any realm, without
  // reading anything the value itself defines.
  // oxlint-disable-next-line typescript/unbound-method
  const nodeType = getOwnPropertyDescriptor(nodePrototype, 'nodeType')?.get
  const createFragment = member(documentPrototype, 'createDocumentFragment')
  const createText = member(documentPrototype, 'createTextNode')
  const appendChild = member(nodePrototype, 'appendChild')
  if (
    nodeType === undefined ||
    typeof createFragment !== 'function' ||
    typeof createText !== 'function' ||
    typeof appendChild !== 'function'
  ) {
    return undefined
  }
  return freeze({
    fragment: () => apply(createFragment, page, []) as DocumentFragment,
    text: (value: string) => apply(createText, page, [value]) as Node,
    append: (parent: Node, child: Node): void => {
      apply(appendChild, parent, [child])
    },
    isElement: (value: unknown): boolean => {
      if (value === null || typeof value !== 'object') {
        return false
      }
      try {
        return apply(nodeType, value, []) === 1
      } catch {
        return false
      }
    }
  })
}

/** A failure a message recorded: its type and the parameter's slot. */
type Recorded = readonly [MessageErrorType, number]

/**
 * The binding a lowered module formats with in `module`'s locale: one handle
 * per message, which no other binding accepts, a `format` that checks each
 * call's values against the message's parameter names and kinds first, and
 * a `nodes` that checks its elements and values alike and assembles the
 * message's parts into DOM nodes. A call whose parameters or elements do
 * not fit the message throws whatever `policy` says. A value the message
 * cannot take is a value failure of each expression that reads it, which
 * `policy` throws or reports once the message has formatted, before any
 * element is created.
 *
 * @param module - The locale's generated module.
 * @param policy - What a call does when a value fails.
 * @param timeZone - The time zone instants are shown in, unless a message
 *   names one.
 * @returns The frozen binding.
 */
export function bindingFor(
  module: LocaleMessages,
  policy: FailurePolicy,
  timeZone: string
): Binding {
  const handles = freeze(module.messages.map(() => freeze({})))
  const indexes = new WeakMap<object, number>(handles.map((handle, index) => [handle, index]))
  // What the call being formatted records. Formatting runs no code an
  // application gives it, so no other call starts before this one returns;
  // assembly calls the application's functions only after it is taken.
  let recorded: Recorded[] | undefined
  const context: FormatContext = freeze({
    fail(type: MessageErrorType, slot: number): void {
      const list = (recorded ??= [])
      list[list.length] = [type, slot]
    },
    timeZone
  })
  const indexOf = (handle: object, use: number): number => {
    const index = indexes.get(handle)
    if (index === undefined) {
      throw new IntlifyError(`use ${use}: the handle is not one of this Localizer's`)
    }
    return index
  }
  const formatted = <T>(
    index: number,
    use: number,
    parameters: unknown,
    write: (slots: readonly SlotValue[], context: FormatContext) => T
  ): T => {
    const names = module.parameters[index]
    const { slots, reasons } = checkValues(names, module.kinds[index], parameters, use)
    recorded = undefined
    const output = write(slots, context)
    const failures = recorded as Recorded[] | undefined
    recorded = undefined
    if (failures === undefined) {
      return output
    }
    const errors: MessageError[] = []
    for (let at = 0; at < failures.length; at++) {
      const type = failures[at][0]
      const slot = failures[at][1]
      const parameter = slot < 0 ? '' : names[slot]
      errors[at] = new MessageError(
        type,
        parameter,
        module.locale,
        use,
        reasonOf(type, parameter, reasons[slot])
      )
    }
    if (policy.errors === 'throw') {
      throw errors[0]
    }
    for (let at = 0; at < errors.length; at++) {
      policy.onError(errors[at])
    }
    return output
  }
  const format = (handle: object, use: number, parameters?: unknown): string => {
    const index = indexOf(handle, use)
    const write = module.messages[index]
    if (typeof write !== 'function') {
      throw new IntlifyError(`use ${use}: the message is not built to be formatted to text`)
    }
    return formatted(index, use, parameters, write)
  }
  const nodes = (
    handle: object,
    use: number,
    elements: unknown,
    parameters?: unknown
  ): DocumentFragment => {
    const index = indexOf(handle, use)
    const write = module.parts?.[index]
    const names = module.markup?.[index]
    if (typeof write !== 'function' || names === null || names === undefined) {
      throw new IntlifyError(`use ${use}: the message is not built to be assembled into nodes`)
    }
    if (dom === undefined) {
      throw new IntlifyError(`use ${use}: this platform has no DOM to assemble nodes in`)
    }
    const creators = creatorsOf(names, elements, use)
    return assemble(formatted(index, use, parameters, write), creators, use, dom)
  }
  return freeze({ format, nodes, handles })
}

/** What creates the element of one markup name, with the markup's options. */
type Create = (options: Readonly<Record<string, string | number>>) => unknown

/**
 * The functions `elements` gives under `names`, the markup names the build
 * fixed from the source message, each read as an own data property. A
 * name a translation writes is never read, so message content never
 * chooses a property of the application's object.
 *
 * @param names - The source message's markup names.
 * @param elements - The use's elements, as the call gives them.
 * @param use - The use's number, for the error.
 * @returns Each function, by markup name.
 * @throws {IntlifyError} When `elements` is not an object, or a name has no
 *   function as its own data property.
 */
function creatorsOf(
  names: readonly string[],
  elements: unknown,
  use: number
): ReadonlyMap<string, Create> {
  if (elements === null || typeof elements !== 'object') {
    throw new IntlifyError(`use ${use}: the elements are not an object`)
  }
  const creators = new Map<string, Create>()
  for (let at = 0; at < names.length; at++) {
    const creator: unknown = getOwnPropertyDescriptor(elements, names[at])?.value
    if (typeof creator !== 'function') {
      throw new IntlifyError(
        `use ${use}: the elements give no function for the markup ${names[at]}`
      )
    }
    creators.set(names[at], creator as Create)
  }
  return creators
}

/**
 * Assemble `parts` into a fragment: each string as a Text node, which
 * parses nothing, and each open or standalone markup as the element its
 * function creates with its options, appended after the children the
 * function gave it. The nodes up to an open markup's close markup, which
 * the build has checked nest, are appended to its element.
 *
 * @param parts - The message's parts.
 * @param creators - The function of each source markup name.
 * @param use - The use's number, for the error.
 * @param methods - The engine's DOM methods.
 * @returns The fragment.
 * @throws {IntlifyError} When a function returns something other than an
 *   element, or an element this call has already placed, or when markup
 *   is not one the source message names.
 */
function assemble(
  parts: readonly MessagePart[],
  creators: ReadonlyMap<string, Create>,
  use: number,
  methods: DomMethods
): DocumentFragment {
  const fragment = methods.fragment()
  const parents: Node[] = [fragment]
  const placed = new Set<unknown>()
  for (let at = 0; at < parts.length; at++) {
    const part = parts[at]
    const parent = parents[parents.length - 1]
    if (typeof part === 'string') {
      methods.append(parent, methods.text(part))
      continue
    }
    // Read by position, not through the array's iterator.
    const form = part[0]
    const name = part[1]
    if (form === 1) {
      if (parents.length > 1) {
        parents.length -= 1
      }
      continue
    }
    const creator = creators.get(name)
    if (creator === undefined) {
      throw new IntlifyError(`use ${use}: the markup ${name} is not one the source message names`)
    }
    const element = creator(optionsOf(part[2]))
    if (!methods.isElement(element)) {
      throw new IntlifyError(`use ${use}: the function for the markup ${name} returned no element`)
    }
    if (placed.has(element)) {
      throw new IntlifyError(
        `use ${use}: the function for the markup ${name} returned an element this call already placed`
      )
    }
    placed.add(element)
    methods.append(parent, element as Node)
    if (form === 0) {
      parents[parents.length] = element as Node
    }
  }
  return fragment
}

/**
 * The options a markup's function is called with: each option whose value
 * did not fail, frozen, without a prototype, so a name such as `__proto__`
 * is an option like any other.
 *
 * @param options - Each name followed by its value, if the markup has any.
 * @returns The options.
 */
function optionsOf(
  options: readonly (string | number | undefined)[] | undefined
): Readonly<Record<string, string | number>> {
  const resolved = create(null) as Record<string, string | number>
  if (options !== undefined) {
    for (let at = 0; at + 1 < options.length; at += 2) {
      const value = options[at + 1]
      if (value !== undefined) {
        resolved[options[at] as string] = value
      }
    }
  }
  return freeze(resolved)
}

/**
 * What a value failure of `type` says about the parameter `name`.
 *
 * @param type - The MF2 error type.
 * @param name - The parameter.
 * @param mismatch - Why the call's value is not one the parameter takes, when it is not.
 * @returns The reason.
 */
function reasonOf(type: MessageErrorType, name: string, mismatch: string | undefined): string {
  if (name === '') {
    return 'this platform cannot format a literal of the message as it asks'
  }
  switch (type) {
    case 'unresolved-variable':
      return `the value of ${name} is undefined or null`
    case 'bad-operand':
      return `the value of ${name} ${mismatch ?? 'is not one the message can format'}`
    case 'bad-option':
      return `an option of the expression reading ${name} has a value it does not take`
    case 'bad-selector':
      return `no variant can be selected on ${name}, so the catch-all is shown`
    case 'unsupported-operation':
      return `this platform cannot format ${name} as the message asks`
  }
}

/**
 * Check a call's values against its message's parameter names and kinds, and
 * give them in slot order. A text parameter takes a string, a number
 * parameter a finite number, and a parameter that takes either a string or
 * a finite number; nothing is converted. A value that is
 * `undefined` or `null` is given as `undefined`, and a value of another kind
 * as `null`, so the message resolves each expression reading it to its
 * fallback value.
 *
 * @param names - The message's canonical parameter names, in slot order.
 * @param kinds - The kind of each name.
 * @param parameters - The call's parameter object, absent for none.
 * @param use - The use's number, for the error.
 * @returns The values, in slot order.
 * @throws {IntlifyError} When the parameters do not fit the message: they
 *   are not a plain object, a name is a symbol or an accessor, a name of the
 *   message is not given, or a name is not one of the message's.
 */
export function slotValues(
  names: readonly string[],
  kinds: readonly ParameterKind[],
  parameters: unknown,
  use: number
): SlotValue[] {
  return checkValues(names, kinds, parameters, use).slots
}

function checkValues(
  names: readonly string[],
  kinds: readonly ParameterKind[],
  parameters: unknown,
  use: number
): { slots: SlotValue[]; reasons: (string | undefined)[] } {
  const fail = (reason: string): never => {
    throw new IntlifyError(`use ${use}: ${reason}`)
  }
  if (parameters === undefined) {
    if (names.length > 0) {
      fail(`the value of ${names[0]} is missing`)
    }
    return { slots: [], reasons: [] }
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
  const slots: SlotValue[] = []
  const reasons: (string | undefined)[] = []
  for (let slot = 0; slot < names.length; slot++) {
    const value = values.get(names[slot])
    if (value === undefined || value === null) {
      slots[slot] = undefined
      continue
    }
    if (kinds[slot] === 'date-time') {
      const date = dateTimeOf(value)
      if (typeof date === 'string') {
        slots[slot] = null
        reasons[slot] = date
      } else {
        slots[slot] = date
      }
      continue
    }
    if (kinds[slot] === 'amount') {
      const amount = amountOf(value)
      if (typeof amount === 'string') {
        slots[slot] = null
        reasons[slot] = amount
      } else {
        slots[slot] = amount
      }
      continue
    }
    const mismatch = mismatchOf(value, kinds[slot], names[slot])
    if (mismatch === undefined) {
      slots[slot] = value as string | number
    } else {
      slots[slot] = null
      reasons[slot] = mismatch
    }
  }
  return { slots, reasons }
}

/**
 * Why `value` is not one a parameter of `kind` takes, or `undefined` when it
 * is.
 *
 * @param value - The call's value, neither `undefined` nor `null`.
 * @param kind - The parameter's kind.
 * @param name - The parameter's name, for the reason.
 * @returns The reason, or `undefined`.
 */
function mismatchOf(value: unknown, kind: ParameterKind, name: string): string | undefined {
  if (kind === 'number' || (kind === 'text-or-number' && typeof value === 'number')) {
    return typeof value === 'number' && finite(value) ? undefined : 'is not a finite number'
  }
  if (typeof value === 'number') {
    return `is a number, but the message formats it as text with {$${name} :string}`
  }
  if (typeof value !== 'string') {
    return kind === 'text' ? 'is not a string' : 'is neither a string nor a finite number'
  }
  return wellFormed(value) ? undefined : 'holds an unpaired surrogate'
}

/** Why a value is not an amount when it is no object to read one from. */
const NOT_AN_AMOUNT = 'is not an amount, an object with a value and a currency'

/**
 * The amount `value` is, or why it is not one, as `readAmount` reads it. A
 * value that throws as it is read, as a revoked proxy does, is not one.
 *
 * @param value - The call's value, neither `undefined` nor `null`.
 * @returns The amount, or the reason.
 */
function amountOf(value: unknown): AmountValue | string {
  try {
    return readAmount(value)
  } catch {
    return NOT_AN_AMOUNT
  }
}

/**
 * The amount `value` is, or why it is not one: a plain object whose own
 * data properties are `value`, a finite number, and `currency`, three ASCII
 * letters. Each is read once; an accessor or an inherited member is not
 * read.
 *
 * @param value - The call's value, neither `undefined` nor `null`.
 * @returns The amount, or the reason.
 */
function readAmount(value: unknown): AmountValue | string {
  if (typeof value !== 'object' || value === null || isArray(value)) {
    return NOT_AN_AMOUNT
  }
  const prototype = getPrototypeOf(value)
  if (prototype !== objectPrototype && prototype !== null) {
    return 'is not a plain object with a value and a currency'
  }
  const number = getOwnPropertyDescriptor(value, 'value')
  if (
    number === undefined ||
    !('value' in number) ||
    typeof number.value !== 'number' ||
    !finite(number.value)
  ) {
    return 'has no finite number as its own value'
  }
  const code = getOwnPropertyDescriptor(value, 'currency')
  const currency =
    code !== undefined && 'value' in code && typeof code.value === 'string'
      ? currencyCode(code.value)
      : undefined
  if (currency === undefined) {
    return 'has no currency code of three letters as its own currency'
  }
  const amount = create(null) as { value: number; currency: string }
  amount.value = number.value
  amount.currency = currency
  return freeze(amount)
}

/**
 * The currency code `text` is, in capitals, or `undefined` for anything
 * but three ASCII letters.
 *
 * @param text - The currency as the call gives it.
 * @returns The code, or `undefined`.
 */
function currencyCode(text: string): string | undefined {
  if (text.length !== 3) {
    return undefined
  }
  let code = ''
  for (let index = 0; index < 3; index++) {
    let unit = apply(charCodeAt, text, [index]) as number
    if (unit >= 0x61 && unit <= 0x7a) {
      unit -= 0x20
    }
    if (unit < 0x41 || unit > 0x5a) {
      return undefined
    }
    code += fromCharCode(unit)
  }
  return code
}

/**
 * The Date-time `value` is, or why it is not one: a `Date`, read once; a
 * string in MF2's date/time literal form naming a date that exists; or one
 * of the engine's own Temporal types, read once. A number is not one.
 *
 * @param value - The call's value, neither `undefined` nor `null`.
 * @returns The Date-time, or the reason.
 */
function dateTimeOf(value: unknown): DateTimeValue | string {
  const other = 'is not a Date, a date string, or a Temporal date or time of this engine'
  if (typeof value === 'string') {
    return (
      dateTimeLiteral(value) ??
      'is a string, but not a date or a date and time as MF2 writes one, such as 2026-12-14T09:30:00'
    )
  }
  if (typeof value === 'number') {
    return 'is a number, not a date; give a Date for an instant'
  }
  if (typeof value !== 'object' || value === null) {
    return other
  }
  let ms: number | undefined
  try {
    ms = apply(getTime, value, []) as number
  } catch {
    // Not a Date.
  }
  if (ms !== undefined) {
    return ms === ms ? dateTimeValue(0, ms, undefined) : 'is an invalid Date'
  }
  if (temporal !== undefined) {
    const { instant, zoned, dateTime, date, time } = temporal
    const readers: (() => DateTimeValue)[] = []
    if (instant !== undefined) {
      readers.push(() => dateTimeValue(0, instant(value), undefined))
    }
    if (zoned !== undefined) {
      readers.push(() => {
        const [ms, zone] = zoned(value)
        return dateTimeValue(0, ms, zone)
      })
    }
    if (dateTime !== undefined) {
      readers.push(() => dateTimeValue(1, dateTime(value), undefined))
    }
    if (date !== undefined) {
      readers.push(() => dateTimeValue(2, date(value), undefined))
    }
    if (time !== undefined) {
      readers.push(() => dateTimeValue(3, time(value), undefined))
    }
    for (const read of readers) {
      try {
        return read()
      } catch {
        // Another type.
      }
    }
  }
  return other
}

/**
 * The milliseconds since the epoch of a date and time of the proleptic
 * Gregorian calendar read as UTC. Unlike `Date.UTC`, which reads the years
 * 0 to 99 as 1900 to 1999, it takes every year as written.
 *
 * @param year - The year.
 * @param month - The month, 1 to 12.
 * @param day - The day of the month.
 * @param hour - The hour.
 * @param minute - The minute.
 * @param second - The second.
 * @param millisecond - The millisecond.
 * @returns The milliseconds.
 */
function utcMs(
  year: number,
  month: number,
  day: number,
  hour: number,
  minute: number,
  second: number,
  millisecond: number
): number {
  const shifted = month <= 2 ? year - 1 : year
  const era = floor(shifted / 400)
  const ofEra = shifted - era * 400
  const ofYear = floor((153 * (month > 2 ? month - 3 : month + 9) + 2) / 5) + day - 1
  const days = era * 146097 + ofEra * 365 + floor(ofEra / 4) - floor(ofEra / 100) + ofYear - 719468
  return ((days * 24 + hour) * 60 + minute) * 60000 + second * 1000 + millisecond
}

/**
 * A frozen Date-time without a prototype.
 *
 * @param kind - 0 for an instant, 1 for a date-time, 2 for a date, 3 for a time.
 * @param ms - The milliseconds, as `kind` says.
 * @param zone - An instant's own time zone, or `undefined`.
 * @returns The Date-time.
 */
function dateTimeValue(kind: 0 | 1 | 2 | 3, ms: number, zone: string | undefined): DateTimeValue {
  const value = create(null) as { kind: 0 | 1 | 2 | 3; ms: number; zone: string | undefined }
  value.kind = kind
  value.ms = ms
  value.zone = zone
  return freeze(value)
}

/**
 * The Date-time MF2's date/time literal `text` is: a date, a floating date
 * and time with seconds and up to three fraction digits, or an instant with
 * `Z` or an offset up to 14 hours, naming a date that exists; or
 * `undefined`.
 *
 * @param text - The string.
 * @returns The Date-time, or `undefined`.
 */
function dateTimeLiteral(text: string): DateTimeValue | undefined {
  const code = (at: number): number =>
    at < text.length ? (apply(charCodeAt, text, [at]) as number) : -1
  const digits = (from: number, to: number): number | undefined => {
    let number = 0
    for (let at = from; at < to; at++) {
      const unit = code(at) - 0x30
      if (unit < 0 || unit > 9) {
        return undefined
      }
      number = number * 10 + unit
    }
    return number
  }
  if (text.length < 10 || code(4) !== 0x2d || code(7) !== 0x2d) {
    return undefined
  }
  const year = digits(0, 4)
  const month = digits(5, 7)
  const day = digits(8, 10)
  if (year === undefined || month === undefined || day === undefined || year === 0) {
    return undefined
  }
  const lengths = [
    31,
    year % 4 === 0 && (year % 100 !== 0 || year % 400 === 0) ? 29 : 28,
    31,
    30,
    31,
    30,
    31,
    31,
    30,
    31,
    30,
    31
  ]
  if (month < 1 || month > 12 || day < 1 || day > lengths[month - 1]) {
    return undefined
  }
  if (text.length === 10) {
    return dateTimeValue(2, utcMs(year, month, day, 0, 0, 0, 0), undefined)
  }
  if (text.length < 19 || code(10) !== 0x54 || code(13) !== 0x3a || code(16) !== 0x3a) {
    return undefined
  }
  const hour = digits(11, 13)
  const minute = digits(14, 16)
  const second = digits(17, 19)
  if (
    hour === undefined ||
    minute === undefined ||
    second === undefined ||
    hour > 23 ||
    minute > 59 ||
    second > 59
  ) {
    return undefined
  }
  let at = 19
  let millisecond = 0
  if (code(at) === 0x2e) {
    let count = 0
    while (code(at + 1 + count) >= 0x30 && code(at + 1 + count) <= 0x39) {
      count++
    }
    const fraction = count >= 1 && count <= 3 ? digits(at + 1, at + 1 + count) : undefined
    if (fraction === undefined) {
      return undefined
    }
    millisecond = fraction * (count === 1 ? 100 : count === 2 ? 10 : 1)
    at += 1 + count
  }
  const local = utcMs(year, month, day, hour, minute, second, millisecond)
  if (at === text.length) {
    return dateTimeValue(1, local, undefined)
  }
  if (at + 1 === text.length && code(at) === 0x5a) {
    return dateTimeValue(0, local, 'UTC')
  }
  const sign = code(at)
  const hours = digits(at + 1, at + 3)
  const minutes = digits(at + 4, at + 6)
  if (
    at + 6 !== text.length ||
    (sign !== 0x2b && sign !== 0x2d) ||
    code(at + 3) !== 0x3a ||
    hours === undefined ||
    minutes === undefined ||
    minutes > 59 ||
    hours > 14 ||
    (hours === 14 && minutes !== 0)
  ) {
    return undefined
  }
  const offset = (hours * 60 + minutes) * (sign === 0x2d ? -1 : 1)
  let zone = ''
  for (let index = at; index < text.length; index++) {
    zone += text[index]
  }
  return dateTimeValue(0, local - offset * 60000, zone)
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
