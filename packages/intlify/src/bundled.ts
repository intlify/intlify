/**
 * @license MIT
 * @author kazuya kawaguchi (a.k.a. kazupon)
 */

/**
 * Whether what a module says reaches the bundle of a production build.
 *
 * A build reads a module and then leaves it out when nothing it keeps uses
 * the module, such as one that only development uses and that a file still
 * imports at its top. Rolldown also leaves out a module whose constants it
 * wrote where other modules use them, and the text of those is shown.
 *
 * @module
 */

/**
 * A chunk of a bundle, as far as the integration reads it.
 */
export type Chunk = {
  /** What the chunk holds of each module it was made from, by the module's ID. */
  readonly modules: Readonly<Record<string, RenderedModule | undefined>>
}

/**
 * What a chunk holds of a module.
 */
export type RenderedModule = {
  /** The length of the module's code in the chunk. */
  readonly renderedLength: number
  /** The module's code in the chunk, before the chunk is minified. */
  readonly code: string | null
}

/**
 * A node of a module's syntax tree, as the build tool parses it.
 */
export type SyntaxNode = {
  /** What the node is, as ESTree names it. */
  readonly type: string
}

/**
 * What a build tool tells of itself and of the modules it read.
 */
export type ModuleReader = {
  /** What the build tool is. Rollup writes no constant of a module into another. */
  readonly meta: { readonly rolldownVersion?: string }
  /** The module of an ID, with its code as every plugin left it, and the IDs of the modules that import it. */
  getModuleInfo(
    id: string
  ): { readonly code?: string | null; readonly importers: readonly string[] } | null
  /** The syntax tree of JavaScript code. */
  parse(code: string): SyntaxNode
}

/**
 * What a build gives its modules as `import.meta.env`, by the names of its values.
 */
export type BuildEnv = Readonly<Record<string, string | boolean>>

/** A value that only the bundler knows, and that may be text. */
export const UNKNOWN = Symbol('unknown')

/** A value that is no text, whatever it is. */
const NO_TEXT = Symbol('no text')

/** What stands for `import.meta` among names. */
const META = 'import.meta'

/** What stands for the namespace of a module itself among names. */
const OWN = 'export'

/** What follows a name that is used in a way that may read any member of it. */
const WHOLE = '.*'

/** How many namespaces are told apart where each is in another. One may be in itself. */
const NESTED = 4

/**
 * What a bundler writes where a constant is used, as far as code tells it.
 */
type Value = string | number | boolean | null | symbol | Constants

/**
 * Constants by their names. Those of a namespace are a value too.
 */
interface Constants extends ReadonlyMap<string, Value> {}

/**
 * A module that imports others.
 */
type Importer = {
  /** The module's syntax tree, as every plugin left its code. */
  readonly program: Program
  /**
   * What it uses, as {@link usedBy} gives it, and the members of {@link OWN}
   * that the bundle has; nothing when the bundle holds no code of it.
   */
  readonly uses: ReadonlySet<string>
  /** The strings its code in the bundle holds, and {@link UNKNOWN}, which any code may hold. */
  readonly strings: ReadonlySet<Value>
}

/**
 * Tell whether a bundle holds what a module says: a chunk holds code of it,
 * or code of a module that uses a constant of it, with the constant's text. A
 * module that only passes a constant on has such code too, where the bundle
 * has a namespace of that module.
 *
 * What is not known here is taken to be so. A constant that is made of others
 * may hold any text, and code may stay in the bundle whatever condition it is
 * under, so the same text in the module that uses it may be the constant's. A
 * build that stops says why, and text that is shown as it is written does not.
 *
 * @param reader - The build tool.
 * @param chunks - The chunks of the bundle.
 * @param env - What the build gives as `import.meta.env`.
 * @returns What tells it of a module, by the module's ID; it is so of one that cannot be read.
 */
export function heldIn(
  reader: ModuleReader,
  chunks: readonly Chunk[],
  env: BuildEnv
): (id: string) => boolean {
  // Whether a build is for a server is not told here, and is no text.
  const settings = new Map<string, Value>([['SSR', NO_TEXT], ...Object.entries(env)])
  const meta: Constants = new Map([['env', settings]])
  const renderedOf = (id: string): RenderedModule | undefined =>
    chunks.map(({ modules }) => modules[id]).find(module => (module?.renderedLength ?? 0) > 0)
  const programOf = (id: string): Program => parsed(reader, reader.getModuleInfo(id)?.code)
  // One module may import many of those that are asked of.
  const importers = new Map<string, Importer>()
  const importerOf = (id: string): Importer => {
    const known = importers.get(id)
    if (known !== undefined) {
      return known
    }
    const program = programOf(id)
    const rendered = renderedOf(id)
    const nodes = rendered === undefined ? [] : nodesOf(parsed(reader, rendered.code))
    const importer = {
      program,
      uses: new Set(rendered === undefined ? [] : [...usedBy(program, meta), ...ownNamesIn(nodes)]),
      strings: new Set<Value>([UNKNOWN, ...stringsIn(nodes)])
    }
    importers.set(id, importer)
    return importer
  }
  const isShown = (id: string, constants: Constants, asked: Set<string>): boolean =>
    (reader.getModuleInfo(id)?.importers ?? []).some(user => {
      const { program, uses, strings } = importerOf(user)
      const given = givenTo(program, constants)
      const passed = passedOnBy(program, constants, given, meta)
      const known = usesOf(new Map([...given, [OWN, passed]]))
      if (known.some(([use, value]) => uses.has(use) && strings.has(value))) {
        return true
      }
      // Modules may import each other, and pass on what they are given.
      const others = [...passed].filter(constant => {
        const key = JSON.stringify([user, usesOf(new Map([constant]))])
        return !asked.has(key) && asked.add(key)
      })
      return others.length > 0 && isShown(user, new Map(others), asked)
    })
  return id => {
    if (renderedOf(id) !== undefined) {
      return true
    }
    if (reader.meta.rolldownVersion === undefined) {
      return false
    }
    try {
      const constants = constantsOf(programOf(id), meta)
      return constants.size > 0 && isShown(id, constants, new Set())
    } catch {
      return true
    }
  }
}

/**
 * Parse a module's code.
 *
 * @param reader - The build tool.
 * @param code - The code, when the build tool knows it.
 * @returns The syntax tree.
 */
function parsed(reader: ModuleReader, code: string | null | undefined): Program {
  if (typeof code !== 'string') {
    throw new TypeError('the code of a module is not known')
  }
  return reader.parse(code) as Program
}

/**
 * The names a module has for the constants of one it imports.
 *
 * Nothing tells which module an import names, so one of another module under
 * the same name is taken for this one's.
 *
 * @param program - The module's syntax tree.
 * @param constants - The constants, by the names they are exported under.
 * @returns The constants, by the names in the module.
 */
function givenTo(program: Program, constants: Constants): Map<string, Value> {
  const given = new Map<string, Value>()
  for (const { type, imported, local } of program.body.flatMap(
    ({ specifiers = [] }) => specifiers
  )) {
    const name = type === 'ImportDefaultSpecifier' ? 'default' : nameOf(imported)
    const value = type === 'ImportNamespaceSpecifier' ? constants : constants.get(name)
    if (value !== undefined) {
      given.set(nameOf(local), value)
    }
  }
  return given
}

/**
 * The constants that others may import through a module: those of one it
 * imports, and what it makes of them.
 *
 * @param program - The module's syntax tree.
 * @param constants - The constants, by the names they are exported under.
 * @param given - The same, by the names in the module.
 * @param meta - What the build gives as `import.meta`.
 * @returns The constants, by the names the module exports them under.
 */
function passedOnBy(
  program: Program,
  constants: Constants,
  given: Constants,
  meta: Constants
): Map<string, Value> {
  const passed = constantsOf(program, meta, given)
  for (const { type, source, exported, specifiers = [] } of program.body) {
    if (type === 'ExportAllDeclaration') {
      for (const [name, value] of exported ? [[nameOf(exported), constants] as const] : constants) {
        passed.set(name, value)
      }
    }
    for (const specifier of type === 'ExportNamedDeclaration' && source ? specifiers : []) {
      const value = constants.get(nameOf(specifier.local))
      if (value !== undefined) {
        passed.set(nameOf(specifier.exported), value)
      }
    }
  }
  return passed
}

/**
 * Each constant, with those of namespaces, by what uses it. What is in more
 * than {@link NESTED} namespaces, each in another, is one that is not known.
 *
 * @param constants - The constants.
 * @param nested - How many namespaces they are in.
 * @returns What {@link usesIn} says when code uses it, and its value.
 */
function usesOf(constants: Constants, nested = 0): (readonly [use: string, value: Value])[] {
  return [...constants].flatMap(([name, value]) => {
    if (!(value instanceof Map)) {
      return [[name, value] as const]
    }
    if (nested === NESTED) {
      return [[name, UNKNOWN] as const]
    }
    return usesOf(value, nested + 1).flatMap(([use, member]) => [
      [`${name}.${use}`, member] as const,
      [`${name}${WHOLE}`, member] as const
    ])
  })
}

/**
 * Read the constants of a module that a bundler may write where they are
 * used. No chunk names the module then, though its text is shown.
 *
 * @param program - The module's syntax tree.
 * @param meta - What the build gives as `import.meta`.
 * @param given - The constants of another module, by the names in this one, to read only what is made of those.
 * @returns The constants that may be text, by the names the module exports them under.
 */
export function constantsOf(
  program: SyntaxNode,
  meta: Constants,
  given?: Constants
): Map<string, Value> {
  const variables = new Map<string, unknown>()
  const exports = new Map<string, unknown>()
  const values = new Map<string, Value>([[META, meta]])
  for (const statement of (program as Program).body) {
    const { type, declaration, source, specifiers = [] } = statement
    const declared = declaration ?? statement
    for (const node of declared.declarations ?? [declared]) {
      const name = nameOf(node.id)
      variables.set(name, node.init ?? node)
      // A pattern gives no name here, and neither does a value that is the default.
      if (declaration && name !== '') {
        exports.set(name, node.init ?? node)
      }
    }
    if (type === 'ExportDefaultDeclaration') {
      exports.set('default', declaration)
    }
    for (const { local, exported } of specifiers) {
      if (type === 'ImportDeclaration') {
        // The module that it imports says what this is.
        values.set(nameOf(local), NO_TEXT)
      } else if (!source) {
        exports.set(nameOf(exported), local)
      }
    }
  }
  for (const [name, value] of given ?? []) {
    values.set(name, value)
  }
  const valueOfName = (name: string): Value => {
    const known = values.get(name)
    if (known !== undefined) {
      return known
    }
    // A name may be given itself, by way of others.
    values.set(name, UNKNOWN)
    const value = valueOf(variables.get(name), valueOfName)
    values.set(name, value)
    return value
  }
  const isMadeOf = (others: Constants, value: unknown): boolean => {
    const names = usesIn([value], meta)
    for (const name of names) {
      if (others.has(name)) {
        return true
      }
      for (const inner of usesIn([variables.get(name)], meta)) {
        names.add(inner)
      }
    }
    return false
  }
  const constants = new Map<string, Value>()
  for (const [name, node] of exports) {
    const value = valueOf(node, valueOfName)
    if (mayBeText(value) && (given === undefined || isMadeOf(given, node))) {
      constants.set(name, value)
    }
  }
  return constants
}

/**
 * Whether a value may be text, which has a letter, or hold some.
 *
 * @param value - The value.
 * @returns Whether it may.
 */
function mayBeText(value: Value): boolean {
  return typeof value === 'string'
    ? /\p{L}/u.test(value)
    : value === UNKNOWN || value instanceof Map
}

/** The kinds of values that a bundler leaves where they are written. */
const LEFT_IN_PLACE = new Set([
  'ArrayExpression',
  'ArrowFunctionExpression',
  'ClassDeclaration',
  'ClassExpression',
  'FunctionDeclaration',
  'FunctionExpression',
  'NewExpression',
  'ObjectExpression'
])

/**
 * Work out what a bundler writes where a value is used.
 *
 * @param part - The value's node.
 * @param valueOfName - What gives the value of a name, or of `import.meta`.
 * @returns The value, as far as code tells it.
 */
function valueOf(part: unknown, valueOfName: (name: string) => Value): Value {
  const node = (part ?? {}) as Code
  const { type, operator, computed, property } = node
  const at = (name: string): Value => valueOf(node[name], valueOfName)
  switch (type) {
    case 'Literal':
      return isWritten(node.value) ? node.value : NO_TEXT
    case 'TemplateLiteral': {
      const [first, ...others] = node.quasis as readonly Quasi[]
      return others.length === 0 ? first.value.cooked : UNKNOWN
    }
    case 'Identifier':
      return valueOfName(nameOf(node))
    case 'MetaProperty':
      return valueOfName(META)
    case 'MemberExpression': {
      const object = at('object')
      const name = computed ? at('property') : nameOf(property as SyntaxNode)
      if (object instanceof Map) {
        return (object as Map<Value, Value>).get(name) ?? UNKNOWN
      }
      return object === UNKNOWN ? UNKNOWN : NO_TEXT
    }
    case 'CallExpression': {
      // It calls the methods of a string that it knows, and leaves other calls.
      const object = valueOf((node.callee as Code).object, valueOfName)
      return typeof object === 'string' ? UNKNOWN : NO_TEXT
    }
    case 'ConditionalExpression': {
      const test = at('test')
      return isWritten(test) ? at(test ? 'consequent' : 'alternate') : UNKNOWN
    }
    case 'LogicalExpression': {
      const left = at('left')
      if (!isWritten(left)) {
        return UNKNOWN
      }
      return isDecidedBy(left, operator) ? left : at('right')
    }
    case 'BinaryExpression': {
      const sides = [at('left'), at('right')]
      if (operator === '+') {
        return sides.some(mayBeText) ? UNKNOWN : NO_TEXT
      }
      return sides.every(isWritten) && (operator === '===' || operator === '!==')
        ? (sides[0] === sides[1]) === (operator === '===')
        : NO_TEXT
    }
    case 'UnaryExpression': {
      const argument = at('argument')
      return operator === '!' && isWritten(argument) ? !argument : NO_TEXT
    }
    default:
      return LEFT_IN_PLACE.has(type) ? NO_TEXT : UNKNOWN
  }
}

/**
 * Whether code writes a value, or tells all of what one is made of.
 *
 * @param value - The value.
 * @returns Whether it does.
 */
function isWritten(value: unknown): value is string | number | boolean | null {
  return value === null || ['string', 'number', 'boolean'].includes(typeof value)
}

/**
 * Whether what is left of a logical operator is the value, without the right.
 *
 * @param left - What is left of it.
 * @param operator - The operator.
 * @returns Whether it is.
 */
function isDecidedBy(left: Value, operator: unknown): boolean {
  return operator === '??' ? left !== null : Boolean(left) === (operator === '||')
}

/**
 * What a module uses in code that a bundler may keep: all but the branches
 * that the build never runs, and the functions that nothing else names.
 *
 * @param program - The module's syntax tree.
 * @param meta - What the build gives as `import.meta`.
 * @returns What it uses, as {@link usesIn} gives it.
 */
function usedBy(program: Program, meta: Constants): Set<string> {
  const functions = new Map<string, unknown>()
  const nodes: unknown[] = []
  for (const statement of program.body) {
    for (const declared of statement.source ? [] : (statement.declarations ?? [statement])) {
      const value = declared.init ?? declared
      if (value.type.includes('Function')) {
        functions.set(nameOf(declared.id), value)
      } else {
        nodes.push(declared)
      }
    }
  }
  return usesIn(nodes, meta, functions)
}

/**
 * The names that code uses, such as `labels`, and the members of those, such
 * as `labels.save`, or {@link WHOLE} of them.
 *
 * @param code - The nodes of the code.
 * @param meta - What the build gives as `import.meta`.
 * @param functions - The functions that are code only once something uses their names.
 * @returns The names and the members.
 */
function usesIn(
  code: readonly unknown[],
  meta: Constants,
  functions = new Map<string, unknown>()
): Set<string> {
  const uses = new Set<string>()
  const nodes = [...code]
  for (const value of nodes) {
    if (typeof value !== 'object' || value === null) {
      continue
    }
    const path = pathOf(value)
    if (path.length > 0) {
      const [name] = path
      nodes.push(functions.get(name))
      functions.delete(name)
      for (const [index] of path.entries()) {
        uses.add(path.slice(0, index + 1).join('.'))
      }
      uses.add(`${path.join('.')}${WHOLE}`)
      continue
    }
    const idle = idlePartsOf(value as Code, meta)
    for (const [name, part] of Object.entries(value)) {
      if (!idle.includes(name)) {
        nodes.push(part)
      }
    }
  }
  return uses
}

/**
 * The parts of a node that a build never runs, or that name nothing of the
 * module, such as a property.
 *
 * @param node - The node.
 * @param meta - What the build gives as `import.meta`.
 * @returns The names of the parts.
 */
function idlePartsOf(node: Code, meta: Constants): readonly string[] {
  const { type, computed, operator } = node
  const isLogical = type === 'LogicalExpression'
  if (!isLogical && type !== 'IfStatement' && type !== 'ConditionalExpression') {
    return computed === false ? ['key', 'property', 'exported'] : ['exported']
  }
  const condition = valueOf(isLogical ? node.left : node.test, name =>
    name === META ? meta : UNKNOWN
  )
  if (!isWritten(condition)) {
    return []
  }
  if (isLogical) {
    return isDecidedBy(condition, operator) ? ['right'] : []
  }
  return [condition ? 'alternate' : 'consequent']
}

/**
 * The names by which a node reads a member of a name, such as `labels.save`.
 *
 * @param value - The node.
 * @returns The name and those of the members; none when the node is anything else.
 */
function pathOf(value: unknown): readonly string[] {
  const { type, object, property, computed } = value as Code
  if (type === 'Identifier') {
    return [nameOf(value as SyntaxNode)]
  }
  if (type !== 'MemberExpression' || computed) {
    return []
  }
  const path = pathOf(object)
  return path.length > 0 ? [...path, nameOf(property as SyntaxNode)] : []
}

/**
 * Every node of code, and each list and each other object that is in one.
 *
 * @param program - The code's syntax tree.
 * @returns The nodes.
 */
function nodesOf(program: Program): readonly Code[] {
  const nodes: Code[] = [program as Code]
  for (const node of nodes) {
    for (const part of Object.values(node)) {
      if (typeof part === 'object' && part !== null) {
        nodes.push(part as Code)
      }
    }
  }
  return nodes
}

/**
 * The strings that code holds.
 *
 * @param nodes - The nodes of the code.
 * @returns The strings.
 */
function stringsIn(nodes: readonly Code[]): string[] {
  return nodes.map(({ value }) => value).filter(value => typeof value === 'string')
}

/**
 * The names that a module's code in a bundle gives through a namespace of the
 * module. A bundler writes one as an object with a function for each name,
 * such as `{ save: () => 'Save' }`, once something uses all of it.
 *
 * @param nodes - The nodes of the code.
 * @returns The names, as members of {@link OWN}.
 */
function ownNamesIn(nodes: readonly Code[]): string[] {
  return nodes
    .filter(
      ({ type, value }) =>
        type === 'Property' && (value as SyntaxNode).type === 'ArrowFunctionExpression'
    )
    .map(({ key }) => `${OWN}.${nameOf(key as SyntaxNode)}`)
}

/**
 * A module's syntax tree, as far as this reads it.
 */
type Program = SyntaxNode & {
  /** The module's statements. */
  readonly body: readonly Statement[]
}

/**
 * A statement of a module, as far as this reads it.
 */
type Statement = SyntaxNode & {
  /** What an export declares; `null` for one that only lists names. */
  readonly declaration?: Declaration | null
  /** The names an import or an export lists. */
  readonly specifiers?: readonly (SyntaxNode & {
    /** The name in the module that is imported. */
    readonly imported?: Named
    /** The name in this module, or in the one an export names. */
    readonly local?: Named
    /** The name for others. */
    readonly exported?: Named
  })[]
  /** The name that an export of all another module exports gives it. */
  readonly exported?: Named | null
  /** The module an import or an export names. */
  readonly source?: SyntaxNode | null
} & Declaration

/**
 * What may declare names: a function, a variable, or a statement of variables.
 */
type Declaration = SyntaxNode & {
  /** The name it declares. */
  readonly id?: Named | null
  /** What it gives a variable. */
  readonly init?: SyntaxNode | null
  /** The variables it declares. */
  readonly declarations?: readonly Declaration[]
}

/**
 * A node that may be a name.
 */
type Named = SyntaxNode & {
  /** The name, when it is one. */
  readonly name?: string
  /** The name, when it is written as a string. */
  readonly value?: unknown
}

/**
 * A part of a template's text.
 */
type Quasi = {
  /** The text. */
  readonly value: { readonly cooked: string }
}

/**
 * Any node of a syntax tree, with its parts.
 */
type Code = SyntaxNode & Readonly<Record<string, unknown>>

/**
 * The name a node is.
 *
 * @param node - The node.
 * @returns The name, or nothing when it is none.
 */
function nameOf(node: SyntaxNode | null | undefined): string {
  const { name, value } = (node ?? {}) as Partial<Named>
  return name ?? (typeof value === 'string' ? value : '')
}
