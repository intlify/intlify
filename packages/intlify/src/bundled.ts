/**
 * @license MIT
 * @author kazuya kawaguchi (a.k.a. kazupon)
 */

/**
 * Whether what a module says reaches the bundle of a production build.
 *
 * A build reads a module and then leaves it out when nothing it keeps uses
 * the module, such as one that only development uses and that a file still
 * imports at its top. A bundler also leaves out a module whose constants it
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
 * What a build tool tells of the modules it read.
 */
export type ModuleReader = {
  /** The module of an ID, with its code as every plugin left it, and the IDs of the modules that import it. */
  getModuleInfo(
    id: string
  ): { readonly code?: string | null; readonly importers: readonly string[] } | null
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

/** The nodes that give a string in them as it is, where any other makes one of it. */
const GIVES_A_PART = new Set([
  'ConditionalExpression',
  'LogicalExpression',
  'VariableDeclaration',
  'VariableDeclarator'
])

/**
 * What a module of the bundle got of those it imports.
 */
type Importer = {
  /** The strings the bundler wrote into it. */
  readonly given: ReadonlySet<string>
  /** Whether another module may import a constant through it. */
  readonly isPassage: boolean
}

/**
 * Tell whether a bundle holds what a module says: a chunk holds code of it,
 * or a module that uses a constant of it got the constant's text instead.
 *
 * @param reader - The build tool.
 * @param chunks - The chunks of the bundle.
 * @returns What tells it of a module, by the module's ID; it is so of one that cannot be read.
 */
export function heldIn(reader: ModuleReader, chunks: readonly Chunk[]): (id: string) => boolean {
  const renderedOf = (id: string): RenderedModule | undefined =>
    chunks.map(({ modules }) => modules[id]).find(module => (module?.renderedLength ?? 0) > 0)
  // One module may import many of those that are asked of.
  const importers = new Map<string, Importer>()
  const importerOf = (id: string): Importer => {
    const rendered = renderedOf(id)
    if (rendered === undefined) {
      return { given: new Set(), isPassage: true }
    }
    const own = parsed(reader, reader.getModuleInfo(id)?.code)
    return { given: writtenInto(own, parsed(reader, rendered.code)), isPassage: passesOn(own) }
  }
  const isGiven = (id: string, texts: ReadonlySet<string | undefined>): boolean => {
    const passages = new Set([id])
    for (const passage of passages) {
      for (const user of reader.getModuleInfo(passage)?.importers ?? []) {
        const importer = importers.get(user) ?? importerOf(user)
        importers.set(user, importer)
        const { given, isPassage } = importer
        if ([...given].some(text => texts.has(text) || texts.has(undefined))) {
          return true
        }
        if (isPassage) {
          passages.add(user)
        }
      }
    }
    return false
  }
  return id => {
    if (renderedOf(id) !== undefined) {
      return true
    }
    try {
      const texts = exportedTexts(parsed(reader, reader.getModuleInfo(id)?.code))
      return texts.size > 0 && isGiven(id, texts)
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
function parsed(reader: ModuleReader, code: string | null | undefined): SyntaxNode {
  if (typeof code !== 'string') {
    throw new TypeError('the code of a module is not known')
  }
  return reader.parse(code)
}

/**
 * The strings a bundler wrote into a module where it names a constant of
 * another. It writes each as a string of its own, whatever the module makes
 * of it: only the minifier joins them, once each module has its code.
 *
 * @param own - The module's syntax tree, as every plugin left its code.
 * @param rendered - The syntax tree of its code in a chunk.
 * @returns Each string with a letter that the chunk's code holds more often.
 */
function writtenInto(own: SyntaxNode, rendered: SyntaxNode): Set<string> {
  const left = new Map<string, number>()
  for (const text of stringsIn(own)) {
    left.set(text, (left.get(text) ?? 0) + 1)
  }
  const written = new Set<string>()
  for (const text of stringsIn(rendered)) {
    const count = left.get(text) ?? 0
    left.set(text, count - 1)
    if (count <= 0) {
      written.add(text)
    }
  }
  return written
}

/**
 * The strings with a letter in code, each as often as the code holds it.
 *
 * @param program - The code's syntax tree.
 * @returns The strings, and each part of a template.
 */
function stringsIn(program: SyntaxNode): string[] {
  const strings: string[] = []
  const nodes: unknown[] = [program]
  while (nodes.length > 0) {
    const node = nodes.pop()
    if (typeof node === 'object' && node !== null) {
      const written = writtenBy(node as SyntaxNode)
      strings.push(...(written ?? []))
      for (const part of written === undefined ? Object.values(node) : []) {
        nodes.push(part)
      }
    }
  }
  return strings
}

/**
 * Whether another module may import through a module what that one imports.
 *
 * @param program - The module's syntax tree.
 * @returns Whether it exports what another module does, or a name it imports.
 */
function passesOn(program: SyntaxNode): boolean {
  const { body } = program as Program
  const imported = new Set(
    body
      .filter(({ type }) => type === 'ImportDeclaration')
      .flatMap(({ specifiers = [] }) => specifiers.map(({ local }) => local?.name))
  )
  return body.some(({ type, source, declaration, specifiers = [] }) => {
    const names = [declaration, ...specifiers.map(({ local }) => local)]
    return (
      type.startsWith('Export') &&
      (Boolean(source) ||
        names.some(node => node?.type === 'Identifier' && imported.has(node.name)))
    )
  })
}

/**
 * The strings with a letter that a module exports. A bundler may write such
 * a constant where it is used, and then no chunk names the module, though
 * its text is shown.
 *
 * @param program - The module's syntax tree.
 * @returns The strings; `undefined` for one that is made of another, which only the bundler knows.
 */
export function exportedTexts(program: SyntaxNode): Set<string | undefined> {
  const values = new Map<string, unknown>()
  const exported: unknown[] = []
  for (const statement of (program as Program).body) {
    const { type, declaration, specifiers = [] } = statement
    if (type.startsWith('Export')) {
      exported.push(declaration, ...specifiers.map(({ local }) => local))
    }
    for (const { id, init } of (declaration ?? statement).declarations ?? []) {
      if (id.name !== undefined) {
        values.set(id.name, init)
      }
    }
  }
  const known = new Map<string, readonly (string | undefined)[]>()
  const textsOfName = (name: string): readonly (string | undefined)[] => {
    const texts = known.get(name)
    if (texts !== undefined) {
      return texts
    }
    // A name may be given itself, by way of others.
    known.set(name, [])
    const found = [...new Set(textsOf(values.get(name), textsOfName))]
    known.set(name, found)
    return found
  }
  return new Set(textsOf(exported, textsOfName))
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
  /** What an export declares. */
  readonly declaration?: Declaration | null
  /** The names an import or an export lists. */
  readonly specifiers?: readonly { readonly local?: Named }[]
  /** The module an import or an export names. */
  readonly source?: SyntaxNode | null
} & Declaration

/**
 * What a statement declares, when that is variables, or else exports.
 */
type Declaration = Named & {
  /** The variables. */
  readonly declarations?: readonly { readonly id: Named; readonly init: SyntaxNode | null }[]
}

/**
 * A node that may be a name.
 */
type Named = SyntaxNode & {
  /** The name, when it is one. */
  readonly name?: string
}

/**
 * The strings with a letter that a bundler may write where a value is used.
 *
 * @param value - The value's node, or a part of it.
 * @param textsOfName - What gives the strings of what the module names.
 * @returns The strings, as {@link exportedTexts} gives them.
 */
function textsOf(
  value: unknown,
  textsOfName: (name: string) => readonly (string | undefined)[]
): readonly (string | undefined)[] {
  if (typeof value !== 'object' || value === null) {
    return []
  }
  if (Array.isArray(value)) {
    return value.flatMap(item => textsOf(item, textsOfName))
  }
  const node = value as SyntaxNode & Readonly<Record<string, unknown>>
  if (KEPT_WHOLE.has(node.type)) {
    return []
  }
  if (node.type === 'Identifier') {
    return textsOfName(String(node.name))
  }
  if (node.type === 'MetaProperty') {
    // The build writes a value of its own where a module reads this.
    return [undefined]
  }
  const texts = writtenBy(node)
  if (texts !== undefined) {
    return texts
  }
  const parts = Object.values(node).flatMap(part => textsOf(part, textsOfName))
  const isPart =
    GIVES_A_PART.has(node.type) ||
    (node.type === 'TemplateLiteral' && (node.expressions as readonly unknown[]).length === 0)
  return isPart || parts.length === 0 ? parts : [undefined]
}

/**
 * The string with a letter that a node writes.
 *
 * @param node - The node.
 * @returns The string alone, or nothing when it has no letter; `undefined` for a node that writes no string itself.
 */
function writtenBy(node: SyntaxNode): string[] | undefined {
  const { type, value } = node as SyntaxNode & { readonly value?: unknown }
  if (type === 'Literal') {
    return withLetter(value)
  }
  return type === 'TemplateElement'
    ? withLetter((value as { readonly cooked: unknown }).cooked)
    : undefined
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
