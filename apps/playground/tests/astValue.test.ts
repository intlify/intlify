import { describe, expect, test } from 'vite-plus/test'

import {
  findAstPathAtOffset,
  getAstBrackets,
  getAstChildren,
  getAstLiteralPreview,
  getAstPreview,
  getAstRange,
  getAstSummary,
  getAstTitle,
  getAstValueClass,
  isAstRecord,
  isPathAncestorOrSelf,
  readRange
} from '../src/ast/astValue.ts'

/** A tree shaped as the playground's: a node over two tokens that touch. */
const tree = {
  type: 'OxMf2ParseResult',
  roots: [
    {
      type: 'Root',
      node: {
        type: 'Node',
        span: { start: 0, end: 10 },
        children: [
          { type: 'Token', span: { start: 0, end: 4 } },
          { type: 'Token', span: { start: 4, end: 10 } }
        ]
      }
    }
  ]
}

describe('isAstRecord', () => {
  test('an object is a record', () => {
    expect(isAstRecord({ type: 'Node' })).toBe(true)
  })

  test('a list is not a record', () => {
    expect(isAstRecord([])).toBe(false)
  })

  test('null is not a record', () => {
    expect(isAstRecord(null)).toBe(false)
  })

  test('a scalar is not a record', () => {
    expect(isAstRecord('Node')).toBe(false)
  })
})

describe('readRange', () => {
  test('reads a pair of numbers', () => {
    expect(readRange([1, 3])).toEqual({ start: 1, end: 3 })
  })

  test('reads an object with a numeric start and end', () => {
    expect(readRange({ start: 1, end: 3 })).toEqual({ start: 1, end: 3 })
  })

  test('refuses a pair that is not two numbers', () => {
    expect(readRange([1, '3'])).toBeNull()
  })

  test('refuses a list of another length', () => {
    expect(readRange([1, 2, 3])).toBeNull()
  })

  test('refuses an object whose start is not a number', () => {
    expect(readRange({ start: '1', end: 3 })).toBeNull()
  })

  test('refuses a scalar', () => {
    expect(readRange(5)).toBeNull()
  })
})

describe('getAstRange', () => {
  test('a record covers its span', () => {
    expect(getAstRange({ span: [2, 5] })).toEqual({ start: 2, end: 5 })
  })

  test('a record without a span covers its range', () => {
    expect(getAstRange({ range: { start: 1, end: 2 } })).toEqual({ start: 1, end: 2 })
  })

  test('the span wins over the range', () => {
    expect(getAstRange({ span: [0, 1], range: [5, 6] })).toEqual({ start: 0, end: 1 })
  })

  test('a list covers nothing', () => {
    expect(getAstRange([[0, 1]])).toBeNull()
  })
})

describe('findAstPathAtOffset', () => {
  test('finds the smallest node that holds the offset', () => {
    expect(findAstPathAtOffset(tree, 6)).toBe('root.roots.0.node.children.1')
  })

  test('an offset where two nodes touch goes to the smaller one', () => {
    expect(findAstPathAtOffset(tree, 4)).toBe('root.roots.0.node.children.0')
  })

  test('of two nodes over the same range, the deeper one is found', () => {
    const nested = { node: { span: [0, 10], child: { span: [0, 10] } } }
    expect(findAstPathAtOffset(nested, 5)).toBe('root.node.child')
  })

  test('the root itself is never found', () => {
    expect(findAstPathAtOffset({ span: [0, 10] }, 5)).toBeNull()
  })

  test('an offset no node holds finds nothing', () => {
    expect(findAstPathAtOffset(tree, 20)).toBeNull()
  })
})

describe('getAstChildren', () => {
  test("a list's children are its items, by index", () => {
    expect(getAstChildren(['a', 'b'], 'root')).toEqual([
      { name: '0', path: 'root.0', value: 'a' },
      { name: '1', path: 'root.1', value: 'b' }
    ])
  })

  test("a record's children are its members, by name", () => {
    expect(getAstChildren({ kind: 'Text' }, 'root.node')).toEqual([
      { name: 'kind', path: 'root.node.kind', value: 'Text' }
    ])
  })

  test('a scalar has no children', () => {
    expect(getAstChildren('Text', 'root')).toEqual([])
  })
})

describe('isPathAncestorOrSelf', () => {
  test('a path is its own ancestor', () => {
    expect(isPathAncestorOrSelf('root.a', 'root.a')).toBe(true)
  })

  test('a path is the ancestor of a path below it', () => {
    expect(isPathAncestorOrSelf('root.a', 'root.a.b')).toBe(true)
  })

  test('a path is not the ancestor of a sibling it is a prefix of', () => {
    expect(isPathAncestorOrSelf('root.a', 'root.ab')).toBe(false)
  })
})

describe('getAstPreview', () => {
  test('a list shows its length', () => {
    expect(getAstPreview([1, 2])).toBe('2 items')
  })

  test('a record shows its member names', () => {
    expect(getAstPreview({ kind: 'Text', span: [0, 1] })).toBe('kind, span')
  })

  test('a scalar shows itself', () => {
    expect(getAstPreview('Text')).toBe('"Text"')
  })
})

describe('getAstLiteralPreview', () => {
  test('a string is quoted', () => {
    expect(getAstLiteralPreview('a "b"')).toBe('"a \\"b\\""')
  })

  test('null is null', () => {
    expect(getAstLiteralPreview(null)).toBe('null')
  })

  test('a number is written as it is', () => {
    expect(getAstLiteralPreview(42)).toBe('42')
  })
})

describe('getAstTitle', () => {
  test('a record is titled by its type', () => {
    expect(getAstTitle({ type: 'Node' })).toBe('Node')
  })

  test('a record without a type is an Object', () => {
    expect(getAstTitle({ kind: 'Text' })).toBe('Object')
  })

  test('a list has no title', () => {
    expect(getAstTitle([])).toBe('')
  })

  test('a scalar has no title', () => {
    expect(getAstTitle('Node')).toBe('')
  })
})

describe('getAstSummary', () => {
  test('a list of one is one item', () => {
    expect(getAstSummary([1])).toBe('1 item')
  })

  test('a list of several is counted in items', () => {
    expect(getAstSummary([1, 2, 3])).toBe('3 items')
  })

  test('a record of five names them all', () => {
    expect(getAstSummary({ a: 1, b: 2, c: 3, d: 4, e: 5 })).toBe('a, b, c, d, e')
  })

  test('a record of more names five and counts the rest', () => {
    expect(getAstSummary({ a: 1, b: 2, c: 3, d: 4, e: 5, f: 6, g: 7 })).toBe(
      'a, b, c, d, e, ... +2'
    )
  })

  test('a scalar is written as it is', () => {
    expect(getAstSummary(3)).toBe('3')
  })
})

describe('getAstBrackets', () => {
  test('a list opens with a square bracket', () => {
    expect(getAstBrackets([])).toEqual(['[', ']'])
  })

  test('a record opens with a brace', () => {
    expect(getAstBrackets({})).toEqual(['{', '}'])
  })
})

describe('getAstValueClass', () => {
  test('a list', () => {
    expect(getAstValueClass([])).toBe('is-array')
  })

  test('a record', () => {
    expect(getAstValueClass({})).toBe('is-object')
  })

  test('null', () => {
    expect(getAstValueClass(null)).toBe('is-null')
  })

  test('a string', () => {
    expect(getAstValueClass('Text')).toBe('is-string')
  })

  test('a number', () => {
    expect(getAstValueClass(1)).toBe('is-number')
  })
})
