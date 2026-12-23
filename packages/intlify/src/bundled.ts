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
 * Where a module got a text that two of those it imports export, nothing
 * tells which of the two gave it, and each is taken to be held: a build that
 * stops says so, and text that is shown as it is written does not.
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
      const { texts } = exportsOf(parsed(reader, reader.getModuleInfo(id)?.code))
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
 * The bundler also leaves out code of the module, with the strings in it. So
 * the chunk may hold a string no more often than the module does, and yet one
 * that the bundler wrote: it stands where the module names an import.
 *
 * @param own - The module's syntax tree, as every plugin left its code.
 * @param rendered - The syntax tree of its code in a chunk.
 * @returns Each string with a letter that the chunk's code holds more often, in all or in such a place.
 */
function writtenInto(own: SyntaxNode, rendered: SyntaxNode): Set<string> {
  const { strings, uses } = read(own)
  const left = new Map<string, number>()
  const count = (key: string, by: number): number => {
    const now = (left.get(key) ?? 0) + by
    left.set(key, now)
    return now
  }
  for (const [text, place] of strings) {
    count(text, 1)
    count(text + place, 1)
  }
  const written = read(rendered).strings.filter(
    ([text, place]) => count(text, -1) < 0 || (uses.has(place) && count(text + place, -1) < 0)
  )
  return new Set(written.map(([text]) => text))
}

/**
 * What code holds that tells whether a bundler wrote into it.
 */
type Reading = {
  /** Each string with a letter, or part of a template, and where it stands, as often as the code holds it. */
  readonly strings: readonly [text: string, place: string][]
  /** Where the code names what it imports. */
  readonly uses: ReadonlySet<string>
}

/**
 * Read the strings of code, and where it names what it imports.
 *
 * @param program - The code's syntax tree.
 * @returns What it holds.
 */
function read(program: SyntaxNode): Reading {
  const imported = importedBy(program)
  const strings: [string, string][] = []
  const uses = new Set<string>()
  const nodes: [node: unknown, holder: object, key: string][] = [[program, program, '']]
  for (const [value, holder, key] of nodes) {
    if (typeof value !== 'object' || value === null) {
      continue
    }
    const node = value as Named & { readonly object?: Named }
    // The text of a constant is written in place of its name, or of the
    // member of a namespace that it is.
    if (imported.has((node.object ?? node).name)) {
      uses.add(placeIn(holder, key))
    }
    for (const text of writtenBy(node) ?? []) {
      strings.push([text, placeIn(holder, key)])
    }
    for (const [name, part] of Object.entries(node)) {
      // An item of a list stands where the list does.
      nodes.push(Array.isArray(node) ? [part, holder, key] : [part, node, name])
    }
  }
  return { strings, uses }
}

/**
 * What tells a place in a node from others: what the node holds there, and
 * the name of what the node calls, sets, or declares.
 *
 * @param node - The node.
 * @param key - What it holds the place as.
 * @returns The place.
 */
function placeIn(node: object, key: string): string {
  const { type, callee, left, id, key: named } = node as Readonly<Record<string, unknown>>
  const set = type === 'AssignmentExpression' ? left : undefined
  const target = (callee ?? set ?? id ?? named) as (Named & { property?: Named }) | undefined
  return ` ${key} ${(target?.property ?? target)?.name ?? ''}`
}

/**
 * The names a module gives what it imports.
 *
 * @param program - The module's syntax tree.
 * @returns The names.
 */
function importedBy(program: SyntaxNode): Set<string | undefined> {
  const imports = (program as Program).body.filter(({ type }) => type === 'ImportDeclaration')
  return new Set(
    imports.flatMap(({ specifiers = [] }) => specifiers.map(({ local }) => local?.name))
  )
}

/**
 * Whether another module may import through a module what that one imports.
 *
 * @param program - The module's syntax tree.
 * @returns Whether it exports what another module does, or what is made with a name it imports.
 */
function passesOn(program: SyntaxNode): boolean {
  const { names } = exportsOf(program)
  return (
    [...importedBy(program)].some(name => names.has(name)) ||
    (program as Program).body.some(({ type, source }) => type.startsWith('Export') && source)
  )
}

/**
 * What a module exports that a bundler may write where it is used. No chunk
 * names the module then, though its text is shown.
 */
type Exports = {
  /** The strings with a letter; `undefined` for one that is made of another, which only the bundler knows. */
  readonly texts: ReadonlySet<string | undefined>
  /** The names of the module that the exports are, or are made of. */
  readonly names: ReadonlySet<string | undefined>
}

/**
 * Read what a module exports that a bundler may write where it is used.
 *
 * @param program - The module's syntax tree.
 * @returns What it exports.
 */
export function exportsOf(program: SyntaxNode): Exports {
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
  return { texts: new Set(textsOf(exported, textsOfName)), names: new Set(known.keys()) }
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
 * @returns The strings, as {@link Exports} has them.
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
