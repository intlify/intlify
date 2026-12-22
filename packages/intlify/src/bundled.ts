/**
 * @license MIT
 * @author kazuya kawaguchi (a.k.a. kazupon)
 */

/**
 * Whether what a module says reaches the bundle of a production build.
 *
 * A build reads a module and then leaves it out when nothing it keeps uses
 * the module, such as one that only development uses and that a file still
 * imports at its top.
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
}

/**
 * A node of a module's syntax tree, as the build tool parses it.
 */
export type SyntaxNode = {
  /** What the node is, as ESTree names it. */
  readonly type: string
}

/**
 * What a build tool tells of the modules it read.
 */
export type ModuleReader = {
  /** The module of an ID, with its code as every plugin left it. */
  getModuleInfo(id: string): { readonly code?: string | null } | null
  /** The syntax tree of JavaScript code. */
  parse(code: string): SyntaxNode
}

/** The values a bundler leaves where they are written, with the strings in them. */
const KEPT_WHOLE = new Set([
  'ArrayExpression',
  'ArrowFunctionExpression',
  'ClassDeclaration',
  'ClassExpression',
  'FunctionDeclaration',
  'FunctionExpression',
  'ObjectExpression'
])

/**
 * Whether a bundle holds what a module says: a chunk holds code of it, or a
 * constant of it may be written where another module uses it.
 *
 * @param reader - The build tool.
 * @param chunks - The chunks of the bundle.
 * @param id - The module's ID.
 * @returns Whether it does; so it is for a module that cannot be read.
 */
export function isHeld(reader: ModuleReader, chunks: readonly Chunk[], id: string): boolean {
  if (chunks.some(({ modules }) => (modules[id]?.renderedLength ?? 0) > 0)) {
    return true
  }
  const code = reader.getModuleInfo(id)?.code
  if (typeof code !== 'string') {
    return true
  }
  try {
    return exportsText(reader.parse(code))
  } catch {
    return true
  }
}

/**
 * Whether a module exports a string that holds a letter. A bundler may write
 * such a constant where it is used, and then no chunk names the module,
 * though its text is shown.
 *
 * @param program - The module's syntax tree.
 * @returns Whether it does.
 */
export function exportsText(program: SyntaxNode): boolean {
  const { body } = program as unknown as { readonly body: readonly Statement[] }
  const values = new Map<string, unknown>()
  const exported: unknown[] = []
  for (const statement of body) {
    const { type, declaration, specifiers = [] } = statement
    if (type.startsWith('Export')) {
      exported.push(declaration, ...specifiers.map(({ local }) => local))
    }
    for (const { id, init } of statement.declarations ?? []) {
      if (id.name !== undefined) {
        values.set(id.name, init)
      }
    }
  }
  return exported.some(value => holdsText(value, values))
}

/**
 * A statement of a module, as far as this reads it.
 */
type Statement = SyntaxNode & {
  /** What an export declares. */
  readonly declaration?: SyntaxNode | null
  /** The names an export lists. */
  readonly specifiers?: readonly { readonly local?: SyntaxNode }[]
  /** The variables a declaration of them declares. */
  readonly declarations?: readonly {
    readonly id: { readonly name?: string }
    readonly init: SyntaxNode | null
  }[]
}

/**
 * Whether a value may be a string with a letter that a bundler writes where
 * the value is used.
 *
 * @param value - The value's node, or a part of it.
 * @param values - What the module gives each of its names, from which each name followed is removed.
 * @returns Whether it may.
 */
function holdsText(value: unknown, values: Map<string, unknown>): boolean {
  if (typeof value !== 'object' || value === null) {
    return false
  }
  if (Array.isArray(value)) {
    return value.some(item => holdsText(item, values))
  }
  const node = value as SyntaxNode & Readonly<Record<string, unknown>>
  if (KEPT_WHOLE.has(node.type)) {
    return false
  }
  if (node.type === 'Identifier') {
    const name = String(node.name)
    const given = values.get(name)
    values.delete(name)
    return holdsText(given, values)
  }
  if (node.type === 'Literal') {
    return hasLetter(node.value)
  }
  if (node.type === 'TemplateElement') {
    return hasLetter((node.value as { readonly raw: string }).raw)
  }
  return Object.values(node).some(part => holdsText(part, values))
}

/**
 * Whether a value is a string with a letter.
 *
 * @param value - The value.
 * @returns Whether it is.
 */
function hasLetter(value: unknown): boolean {
  return typeof value === 'string' && /\p{L}/u.test(value)
}
