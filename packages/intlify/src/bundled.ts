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
  /** The chunk's code. */
  readonly code: string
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
 * Tell whether a bundle holds what a module says: a chunk holds code of it,
 * or the text of a constant of it, written where another module uses it.
 *
 * @param reader - The build tool.
 * @param chunks - The chunks of the bundle.
 * @returns What tells it of a module, by the module's ID; it is so of one that cannot be read.
 */
export function heldIn(reader: ModuleReader, chunks: readonly Chunk[]): (id: string) => boolean {
  // Few modules ask for it, but one bundle may leave out many that do.
  let written: string | undefined
  const writes = (text: string): boolean => {
    written ??= chunks.map(({ code }) => unescaped(code)).join('\n')
    return written.includes(text)
  }
  return id => {
    if (chunks.some(({ modules }) => (modules[id]?.renderedLength ?? 0) > 0)) {
      return true
    }
    const code = reader.getModuleInfo(id)?.code
    if (typeof code !== 'string') {
      return true
    }
    let texts: readonly (string | undefined)[]
    try {
      texts = exportedTexts(reader.parse(code))
    } catch {
      return true
    }
    return texts.some(text => text === undefined || writes(text))
  }
}

/** An escape in a string: of a character by its number, or of the one after it. */
const ESCAPE =
  /\\(?:u\{0*((?:10|[\dA-Fa-f])?[\dA-Fa-f]{1,4})\}|u([\dA-Fa-f]{4})|x([\dA-Fa-f]{2})|([\s\S]))/g

/** What an escaped character stands for, where that is not itself. */
const ESCAPED: Readonly<Record<string, string>> = { '\n': '', n: '\n', r: '\r', t: '\t' }

/**
 * JavaScript code with each escape in it as the character it stands for: a
 * bundler may write a string with other escapes than its module does.
 *
 * @param code - The code.
 * @returns The code so written, which is none to run.
 */
function unescaped(code: string): string {
  return code
    .replaceAll('\r\n', '\n')
    .replace(ESCAPE, (_escape, braced?: string, four?: string, two?: string, one = '') => {
      const number = braced ?? four ?? two
      return number === undefined
        ? (ESCAPED[one] ?? one)
        : String.fromCodePoint(Number.parseInt(number, 16))
    })
}

/**
 * The strings with a letter that a module exports. A bundler may write such
 * a constant where it is used, and then no chunk names the module, though
 * its text is shown.
 *
 * @param program - The module's syntax tree.
 * @returns Each string, or each part of one; `undefined` for one that a method makes of another, which may be any.
 */
export function exportedTexts(program: SyntaxNode): (string | undefined)[] {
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
  return exported.flatMap(value => textsOf(value, values))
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
 * The strings with a letter that a bundler may write where a value is used.
 *
 * @param value - The value's node, or a part of it.
 * @param values - What the module gives each of its names, from which each name followed is removed.
 * @returns The strings, as {@link exportedTexts} gives them.
 */
function textsOf(value: unknown, values: Map<string, unknown>): (string | undefined)[] {
  if (typeof value !== 'object' || value === null) {
    return []
  }
  if (Array.isArray(value)) {
    return value.flatMap(item => textsOf(item, values))
  }
  const node = value as SyntaxNode & Readonly<Record<string, unknown>>
  if (KEPT_WHOLE.has(node.type)) {
    return []
  }
  if (node.type === 'Identifier') {
    const name = String(node.name)
    const given = values.get(name)
    values.delete(name)
    return textsOf(given, values)
  }
  if (node.type === 'MemberExpression') {
    return textsOf(node.object, values).length > 0 ? [undefined] : []
  }
  if (node.type === 'Literal') {
    return withLetter(node.value)
  }
  if (node.type === 'TemplateElement') {
    return withLetter((node.value as { readonly cooked: unknown }).cooked)
  }
  return Object.values(node).flatMap(part => textsOf(part, values))
}

/**
 * A value, when it is a string with a letter.
 *
 * @param value - The value.
 * @returns The value alone, or nothing.
 */
function withLetter(value: unknown): string[] {
  return typeof value === 'string' && /\p{L}/u.test(value) ? [value] : []
}
