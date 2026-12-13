/**
 * Reading the tree the playground shows: its values, their ranges and paths.
 *
 * @module
 */

import type { SourceRange } from '../types/playground.ts'

/** One child of a value of the tree. */
export type AstChild = {
  /** The index or member name. */
  name: string
  /** The path, its parent's and the name joined with `.`. */
  path: string
  /** The child itself. */
  value: unknown
}

/**
 * The path of the smallest node whose range holds `offset`, the deepest of
 * equal ones.
 *
 * @param value - The tree.
 * @param offset - A byte offset in the source.
 * @returns The path, such as `root.0.node`, or `null` when no node holds the offset.
 */
export function findAstPathAtOffset(value: unknown, offset: number): string | null {
  let matchPath: string | null = null
  let matchDepth = -1
  let matchSpan = Number.POSITIVE_INFINITY

  function visit(item: unknown, path: string, depth: number): void {
    const range = getAstRange(item)

    if (range && path !== 'root' && range.start <= offset && offset <= range.end) {
      const span = range.end - range.start

      if (matchPath === null || span < matchSpan || (span === matchSpan && depth > matchDepth)) {
        matchPath = path
        matchDepth = depth
        matchSpan = span
      }
    }

    if (Array.isArray(item)) {
      item.forEach((child, index) => visit(child, `${path}.${index}`, depth + 1))
      return
    }

    if (isAstRecord(item)) {
      Object.entries(item).forEach(([key, child]) => {
        visit(child, `${path}.${key}`, depth + 1)
      })
    }
  }

  visit(value, 'root', 0)

  return matchPath
}

/**
 * Whether `targetPath` is `path` or lies below it.
 *
 * @param path - A node's path.
 * @param targetPath - Another path.
 * @returns Whether the target is the node or one of its descendants.
 */
export function isPathAncestorOrSelf(path: string, targetPath: string): boolean {
  return targetPath === path || targetPath.startsWith(`${path}.`)
}

/**
 * Whether a value is an object node of the tree, rather than a list or a
 * scalar.
 *
 * @param value - A value of the tree.
 * @returns Whether it is a plain record.
 */
export function isAstRecord(value: unknown): value is Record<string, unknown> {
  return value !== null && typeof value === 'object' && !Array.isArray(value)
}

/**
 * The children of a value, each with its name and path.
 *
 * @param value - A value of the tree.
 * @param path - The value's path.
 * @returns A list's items by index, a record's members by name, or nothing.
 */
export function getAstChildren(value: unknown, path: string): AstChild[] {
  if (Array.isArray(value)) {
    return value.map((item, index) => ({
      name: String(index),
      path: `${path}.${index}`,
      value: item
    }))
  }

  if (!isAstRecord(value)) {
    return []
  }

  return Object.entries(value).map(([name, item]) => ({
    name,
    path: `${path}.${name}`,
    value: item
  }))
}

/**
 * The source range a record covers, from its `span` or its `range`.
 *
 * @param value - A value of the tree.
 * @returns The range, or `null` for a value that covers none.
 */
export function getAstRange(value: unknown): SourceRange | null {
  if (!isAstRecord(value)) {
    return null
  }

  return readRange(value.span) ?? readRange(value.range)
}

/**
 * Read a range written as `[start, end]` or as `{ start, end }`.
 *
 * @param value - The value to read.
 * @returns The range, or `null` when the value is neither.
 */
export function readRange(value: unknown): SourceRange | null {
  if (Array.isArray(value)) {
    return value.length === 2 && typeof value[0] === 'number' && typeof value[1] === 'number'
      ? { start: value[0], end: value[1] }
      : null
  }

  if (isAstRecord(value) && typeof value.start === 'number' && typeof value.end === 'number') {
    return { start: value.start, end: value.end }
  }

  return null
}

/**
 * What a collapsed value shows: a summary of a list or record, or a scalar
 * as it is written.
 *
 * @param value - A value of the tree.
 * @returns The preview text.
 */
export function getAstPreview(value: unknown): string {
  if (Array.isArray(value) || isAstRecord(value)) {
    return getAstSummary(value)
  }

  return getAstLiteralPreview(value)
}

/**
 * A scalar as it is written: a string quoted, anything else as text.
 *
 * @param value - A scalar of the tree.
 * @returns The text.
 */
export function getAstLiteralPreview(value: unknown): string {
  if (typeof value === 'string') {
    return JSON.stringify(value)
  }

  // The callers show a list or a record by its members, so only a scalar is
  // written here.
  // oxlint-disable-next-line typescript/no-base-to-string
  return value === null ? 'null' : String(value)
}

/**
 * The title of a record: its `type`, or `Object`.
 *
 * @param value - A value of the tree.
 * @returns The title, empty for a list or a scalar.
 */
export function getAstTitle(value: unknown): string {
  if (Array.isArray(value)) {
    return ''
  }

  if (isAstRecord(value)) {
    return typeof value.type === 'string' ? value.type : 'Object'
  }

  return ''
}

/**
 * A one-line summary: a list's length, or a record's first five member
 * names.
 *
 * @param value - A value of the tree.
 * @returns The summary.
 */
export function getAstSummary(value: unknown): string {
  if (Array.isArray(value)) {
    return `${value.length} ${value.length === 1 ? 'item' : 'items'}`
  }

  if (isAstRecord(value)) {
    const keys = Object.keys(value)
    return `${keys.slice(0, 5).join(', ')}${keys.length > 5 ? `, ... +${keys.length - 5}` : ''}`
  }

  return getAstLiteralPreview(value)
}

/**
 * The brackets a value opens and closes with.
 *
 * @param value - A list or record of the tree.
 * @returns `[` and `]` for a list, `{` and `}` otherwise.
 */
export function getAstBrackets(value: unknown): [string, string] {
  return Array.isArray(value) ? ['[', ']'] : ['{', '}']
}

/**
 * The class that styles a value by its kind.
 *
 * @param value - A value of the tree.
 * @returns `is-array`, `is-object`, `is-null`, or `is-` and its `typeof`.
 */
export function getAstValueClass(value: unknown): string {
  if (Array.isArray(value)) {
    return 'is-array'
  }

  if (isAstRecord(value)) {
    return 'is-object'
  }

  if (value === null) {
    return 'is-null'
  }

  return `is-${typeof value}`
}
