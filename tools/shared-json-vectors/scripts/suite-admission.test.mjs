import { readFileSync } from 'node:fs'

import { expect, test } from 'vite-plus/test'

import {
  canonicalSnapshot,
  caseNotation,
  missingOwnCases,
  namesCase,
  programmaticLocator,
  rowCaseId,
  safeUri,
  sameNode,
  vectorNotation
} from './suite-admission.mjs'

const committed = JSON.parse(
  readFileSync(
    new URL('../../../crates/intlify_config/fixtures/snapshot/vectors.json', import.meta.url),
    'utf8'
  )
).snapshots

/**
 * A terminal marker naming `maxNodes`, in the Case Schema's notation.
 *
 * @param witness - The marker's witness, as decimal text.
 * @returns The marker node.
 */
const marker = witness => ({
  marker: {
    reason: 'bootstrap-limit-exceeded',
    boundPath: 'bootstrapOnly.snapshot.maxNodes',
    witness
  }
})

test('reads a number from its JSON text as the binary64 it gives', () => {
  const number = text => sameNode({ number: text }, { number: '2' })
  for (const text of ['2', '2.0', '20e-1', '2E0', '0.2e1']) {
    expect(number(text), text).toBe(true)
  }
  for (const text of ['02', '0x2', ' 2', '2.', '+2', '3', 'Infinity']) {
    expect(number(text), text).toBe(false)
  }
  expect(sameNode({ number: 2 }, { number: '2' })).toBe(false)
  expect(sameNode({ number: '-0' }, { number: '0' })).toBe(true)
})

test('reads an array element by element', () => {
  const vector = { array: [{ null: null }, { boolean: true }] }
  expect(sameNode({ array: [{ null: null }, { boolean: true }] }, vector)).toBe(true)
  expect(sameNode({ array: [{ null: null }] }, vector)).toBe(false)
  expect(sameNode({ array: [{ null: null }, { boolean: false }] }, vector)).toBe(false)
  expect(sameNode({ array: [{ null: null }, { boolean: true }, { null: null }] }, vector)).toBe(
    false
  )
})

test('reads an object pair by pair under unique keys, in any order', () => {
  const vector = {
    object: [
      ['a', { number: '0' }],
      ['b', { string: 'x' }]
    ]
  }
  const reads = pairs => sameNode({ object: pairs }, vector)
  expect(
    reads([
      ['b', { string: 'x' }],
      ['a', { number: '-0' }]
    ])
  ).toBe(true)
  // A pair more, a pair of three items, another value, a repeated key.
  expect(
    reads([
      ['a', { number: '0' }],
      ['b', { string: 'x' }],
      ['c', { null: null }]
    ])
  ).toBe(false)
  expect(
    reads([
      ['a', { number: '0' }, { null: null }],
      ['b', { string: 'x' }]
    ])
  ).toBe(false)
  expect(
    reads([
      ['a', { number: '0' }],
      ['b', { string: 'y' }]
    ])
  ).toBe(false)
  expect(
    reads([
      ['a', { number: '0' }],
      ['a', { number: '0' }]
    ])
  ).toBe(false)
})

test('reads a node of one member, of its vector node variant', () => {
  expect(sameNode({ number: '2', null: null }, { number: '2' })).toBe(false)
  expect(sameNode({ array: [] }, { number: '2' })).toBe(false)
  expect(sameNode({ object: [] }, { string: 's' })).toBe(false)
  expect(sameNode(null, { null: null })).toBe(false)
})

test('reads a leaf or a marker as the vector writes it', () => {
  expect(sameNode({ string: 's' }, { string: 's' })).toBe(true)
  expect(sameNode({ string: 't' }, { string: 's' })).toBe(false)
  expect(sameNode({ boolean: false }, { boolean: true })).toBe(false)
  const vector = vectorNotation(marker('4'))
  expect(vector.marker.bound).toBe('bootstrapOnly.snapshot.maxNodes')
  expect(sameNode(marker('4'), vector)).toBe(true)
  expect(sameNode(marker('5'), vector)).toBe(false)
})

test('writes a vector node in the case notation and back', () => {
  const tree = { array: [{ string: 's' }, vectorNotation(marker('2'))] }
  expect(caseNotation(tree)).toEqual({ array: [{ string: 's' }, marker('2')] })
  expect(vectorNotation(caseNotation(tree))).toEqual(tree)
})

test('admits a Snapshot as the vector its tree and digest stand for', () => {
  const vectors = [
    { snapshot: { array: [{ number: '2' }] }, digest: 'sha256:a' },
    { snapshot: { array: [vectorNotation(marker('2'))] }, digest: 'sha256:b' }
  ]
  expect(
    canonicalSnapshot({ snapshot: { array: [{ number: '2.0' }] }, digest: 'sha256:a' }, vectors)
  ).toEqual({ snapshot: { array: [{ number: '2' }] }, digest: 'sha256:a' })
  expect(
    canonicalSnapshot({ snapshot: { array: [marker('2')] }, digest: 'sha256:b' }, vectors)
  ).toEqual({
    snapshot: { array: [marker('2')] },
    digest: 'sha256:b'
  })
  // The tree of one vector under another's digest, and a tree of none.
  expect(
    canonicalSnapshot({ snapshot: { array: [{ number: '2' }] }, digest: 'sha256:b' }, vectors)
  ).toBeUndefined()
  expect(
    canonicalSnapshot({ snapshot: { array: [{ number: '3' }] }, digest: 'sha256:a' }, vectors)
  ).toBeUndefined()
})

test('admits each committed Snapshot vector as itself', () => {
  for (const vector of committed) {
    const snapshot = { snapshot: caseNotation(vector.snapshot), digest: vector.digest }
    expect(canonicalSnapshot(snapshot, committed), vector.id).toEqual(snapshot)
  }
})

test('reads a canonical safe-uri, and nothing a safe-uri cannot hold', () => {
  for (const payload of [
    'https://xn--bcher-kva.example:8443/~x/a%2Fb',
    'http://example.com/a/b',
    'urn:example:a'
  ]) {
    expect(safeUri(payload), payload).toBe(true)
  }
  for (const payload of [
    'a/b',
    '/a/b',
    'https://b%C3%BCcher.example/x',
    'HTTPS://example.com/x',
    'https://EXAMPLE.com/x',
    'https://bücher.example/x',
    'https://user@example.com/x',
    'https://example.com/x?q',
    'https://example.com/x#f',
    'file:///etc/intlify.json',
    'https://example.com:443/x',
    'https://example.com:08443/x',
    'https://example.com/%zz',
    'https://example.com/%c3%a9',
    'https://example.com/%7Ex',
    'https://example.com/a/../b'
  ]) {
    expect(safeUri(payload), payload).toBe(false)
  }
})

test('admits a non-empty safe-label or a canonical safe-uri as a programmatic locator', () => {
  expect(programmaticLocator('safe-label', 'app')).toBe(true)
  expect(programmaticLocator('safe-label', '')).toBe(false)
  expect(programmaticLocator('safe-uri', 'http://example.com/a/b')).toBe(true)
  expect(programmaticLocator('safe-uri', 'a/b')).toBe(false)
  expect(programmaticLocator('relative-path', 'app')).toBe(false)
})

test('names a case by its ID or a variation after a hyphen', () => {
  const row = '015-admission-snapshot-value-rules'
  expect(namesCase(row, row)).toBe(true)
  expect(namesCase(`${row}-non-finite-number`, row)).toBe(true)
  expect(namesCase(`${row}x`, row)).toBe(false)
  expect(namesCase('015-admission-snapshot-value', row)).toBe(false)
})

test('finds each of a kind own cases the suite does not list', () => {
  const rows = [
    { check: 'missing-input', reason: 'missing-snapshot' },
    { check: 'value-rules', reason: 'a' },
    { check: 'value-rules', reason: 'b' }
  ]
  expect(rowCaseId('x', rows[0], rows)).toBe('015-admission-x-missing-input')
  expect(rowCaseId('x', rows[2], rows)).toBe('015-admission-x-value-rules-b')
  const own = [
    '015-admission-x-admitted',
    '015-admission-x-missing-input',
    '015-admission-x-value-rules-a',
    '015-admission-x-value-rules-b'
  ]
  expect(missingOwnCases('x', rows, new Set([...own, `${own[0]}-y`]))).toEqual([])
  expect(missingOwnCases('x', rows, new Set(own.slice(1)))).toEqual([own[0]])
  expect(missingOwnCases('x', rows, new Set(own.slice(0, 3)))).toEqual([own[3]])
  expect(missingOwnCases('x', rows, new Set())).toEqual(own)
})
