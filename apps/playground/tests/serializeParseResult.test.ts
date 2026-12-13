import { init, normalizeResult, parseMessage } from '@intlify/ox-mf2-wasm'
import { beforeAll, describe, expect, test } from 'vite-plus/test'

import {
  formatDiagnostic,
  isNodeHandle,
  serializeParseResult
} from '../src/ast/serializeParseResult.ts'

import type { ChildHandle, DiagnosticView, ParseMessageResult } from '@intlify/ox-mf2-wasm'

/** A serialized node, token or trivia, as far as the tests read it. */
type Serialized = {
  readonly type: string
  readonly kind: string
  readonly span: { readonly start: number; readonly end: number }
  readonly children?: readonly Serialized[]
  readonly text?: string
}

/** A serialized result, as far as the tests read it. */
type Tree = {
  readonly type: string
  readonly snapshotBytes: number
  readonly counts: unknown
  readonly roots: readonly { readonly type: string; readonly node: Serialized }[]
  readonly sources: readonly unknown[]
  readonly diagnostics: readonly unknown[]
  readonly sections: readonly unknown[]
}

beforeAll(async () => {
  await init()
})

function parse(source: string): ParseMessageResult {
  return parseMessage(
    { source, path: 'test.mf2', messageId: 'test' },
    { collectTrivia: true, includeDiagnostics: true, includeSourceText: true, includeTrivia: true }
  )
}

function serialized(source: string): Tree {
  const result = parse(source)
  return serializeParseResult(result, normalizeResult(result), 42) as Tree
}

/**
 * Every token below a serialized node, in source order.
 *
 * @param node - The node.
 * @returns The tokens.
 */
function tokens(node: Serialized): Serialized[] {
  return node.type === 'Token' ? [node] : (node.children ?? []).flatMap(tokens)
}

/**
 * The first child below a node that is not a node.
 *
 * @param child - The node to search.
 * @returns The token.
 */
function firstToken(child: ChildHandle): ChildHandle {
  return isNodeHandle(child) ? firstToken(child.children()[0]) : child
}

function unclosed(): DiagnosticView {
  return parse('Hello {$name').diagnostics[0]
}

describe('serializeParseResult', () => {
  test('gives the result as plain values', () => {
    const tree = serialized('Hello {$name}')
    expect(JSON.parse(JSON.stringify(tree))).toEqual(tree)
  })

  test('names the result and keeps its snapshot size and counts', () => {
    const result = parse('Hello {$name}')
    const summary = normalizeResult(result)
    const tree = serializeParseResult(result, summary, 42) as Tree
    expect(tree.type).toBe('OxMf2ParseResult')
    expect(tree.snapshotBytes).toBe(42)
    expect(tree.counts).toEqual(summary.counts)
  })

  test("a root holds its syntax tree, whose node holds the message's", () => {
    const [root] = serialized('Hello {$name}').roots
    expect(root.type).toBe('Root')
    expect(root.node).toMatchObject({ type: 'Node', kind: 'Root' })
    expect(root.node.children?.[0]).toMatchObject({ type: 'Node', kind: 'SimpleMessage' })
  })

  test("the message's tokens spell its source", () => {
    const [root] = serialized('Hello {$name}').roots
    expect(
      tokens(root.node)
        .map(token => token.text)
        .join('')
    ).toBe('Hello {$name}')
  })

  test('a token covers exactly its text', () => {
    const [root] = serialized('Hello {$name}').roots
    for (const token of tokens(root.node)) {
      expect(token.span.end - token.span.start).toBe(token.text?.length)
    }
  })

  test('each source is listed with its path and message', () => {
    expect(serialized('Hello').sources).toEqual([
      {
        type: 'Source',
        id: 0,
        path: 'test.mf2',
        locale: null,
        messageId: 'test',
        baseOffset: 0
      }
    ])
  })

  test('a diagnostic names its severity and code', () => {
    expect(serialized('Hello {$name').diagnostics[0]).toMatchObject({
      type: 'Diagnostic',
      severity: 'Error',
      code: 'UnclosedExpression',
      message: 'unclosed placeholder expression',
      span: { start: 6, end: 12 }
    })
  })

  test('each section names its kind', () => {
    expect(serialized('Hello').sections[0]).toMatchObject({ kind: 1, kindName: 'Roots' })
  })
})

describe('isNodeHandle', () => {
  test('a node is a node', () => {
    expect(isNodeHandle(parse('Hello').roots[0].node())).toBe(true)
  })

  test('a token is not a node', () => {
    expect(isNodeHandle(firstToken(parse('Hello').roots[0].node()))).toBe(false)
  })
})

describe('formatDiagnostic', () => {
  test('a diagnostic at a location names its line and column', () => {
    const diagnostic = unclosed()
    const { line, column } = diagnostic.location ?? { line: 0, column: 0 }
    expect(formatDiagnostic(diagnostic)).toBe(
      `Error UnclosedExpression at ${line}:${column}: unclosed placeholder expression`
    )
  })

  test('a diagnostic without a location names its byte range', () => {
    expect(formatDiagnostic({ ...unclosed(), location: null })).toBe(
      'Error UnclosedExpression at 6..12: unclosed placeholder expression'
    )
  })

  test('a diagnostic without a message says so', () => {
    expect(formatDiagnostic({ ...unclosed(), message: null })).toMatch(/: No diagnostic message$/)
  })
})
