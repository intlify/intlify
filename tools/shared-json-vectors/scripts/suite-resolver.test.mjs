import { expect, test } from 'vite-plus/test'

import { createHash } from 'node:crypto'

import {
  CANARIES,
  ENTRY_FAILURES,
  TWINS,
  canaryProblems,
  heldCanaries,
  loneEntryProblems,
  sameSharedResult,
  sharedTerminalStates,
  submittedTexts,
  twinProblems,
  unsubmittedCanaries
} from './suite-resolver.mjs'

const ENTRY = { domain: 'entry', cause: 'entry-cause' }
const SHARED = { domain: 'shared', cause: 'shared-cause' }

/**
 * An expected outcome with its Shared projection and terminal states.
 *
 * @param outcome - The outcome.
 * @param shared - The Shared projection.
 * @param terminalStates - The terminal states.
 * @returns The expected outcome.
 */
const expected = (outcome, shared, terminalStates) => ({
  outcome,
  resolutionEvidence: { shared, terminalStates }
})

const BLOCKED = expected('blocked', { selected: 'app' }, [SHARED])
const ORIGINAL = { path: 'original.json', outcomes: { file: BLOCKED, programmatic: BLOCKED } }

/**
 * The problem of a twin's side.
 *
 * @param side - The side.
 * @returns The message.
 */
const differs = side =>
  `twin.json: its ${side} entry does not expect the outcome, Shared projection, and Shared terminal state of original`

/**
 * The twin's listing with one side's expected outcome replaced.
 *
 * @param side - The side.
 * @param outcome - The expected outcome on that side.
 * @returns The listing.
 */
const twin = (side, outcome) => ({
  path: 'twin.json',
  outcomes: { file: BLOCKED, programmatic: BLOCKED, [side]: outcome }
})

test('lists the suite twins with their originals', () => {
  expect([...TWINS]).toEqual([
    ['015-locale-default-not-in-project-reformatted', '015-locale-default-not-in-project'],
    ['015-independent-failures-permuted', '015-independent-failures'],
    ['015-resource-violations-across-groups-reordered', '015-resource-violations-across-groups']
  ])
})

test('gives an outcome its Shared terminal states alone', () => {
  expect(sharedTerminalStates(expected('blocked', null, [ENTRY, SHARED]))).toEqual([SHARED])
  expect(sharedTerminalStates(expected('blocked', null, [ENTRY]))).toEqual([])
  expect(sharedTerminalStates({})).toEqual([])
})

test('compares two outcomes by their Shared projection and Shared terminal states', () => {
  const projection = { selected: 'app' }
  expect(
    sameSharedResult(
      expected('blocked', projection, [SHARED]),
      expected('checked', projection, [ENTRY, SHARED])
    )
  ).toBe(true)
  expect(
    sameSharedResult(
      expected('blocked', projection, [SHARED]),
      expected('blocked', { selected: 'admin' }, [SHARED])
    )
  ).toBe(false)
  expect(
    sameSharedResult(expected('blocked', projection, [SHARED]), expected('blocked', projection, []))
  ).toBe(false)
})

test('finds nothing wrong with a twin that agrees with its original', () => {
  const entryOnly = expected('blocked', { selected: 'app' }, [ENTRY, SHARED])
  expect(twinProblems('twin', 'original', twin('file', entryOnly), ORIGINAL)).toEqual([])
})

test('reports each side whose outcome or Shared result differs from the original', () => {
  const report = (side, outcome) => twinProblems('twin', 'original', twin(side, outcome), ORIGINAL)
  expect(report('file', expected('checked', { selected: 'app' }, [SHARED]))).toEqual([
    differs('file')
  ])
  expect(report('programmatic', expected('blocked', { selected: 'admin' }, [SHARED]))).toEqual([
    differs('programmatic')
  ])
  expect(report('file', expected('blocked', { selected: 'app' }, []))).toEqual([differs('file')])
})

test('compares only the sides both pair, and reports a twin that pairs none', () => {
  const fileOnly = { path: 'original.json', outcomes: { file: BLOCKED } }
  expect(twinProblems('twin', 'original', twin('file', BLOCKED), fileOnly)).toEqual([])
  const none = [
    'index: the twin twin and its original original are not listed with a side both pair'
  ]
  expect(twinProblems('twin', 'original', undefined, ORIGINAL)).toEqual(none)
  expect(
    twinProblems(
      'twin',
      'original',
      { path: 'twin.json', outcomes: { programmatic: BLOCKED } },
      fileOnly
    )
  ).toEqual(none)
})

/**
 * A manifest's entries with one side left unpaired for `reason`.
 *
 * @param side - The side left unpaired.
 * @param reason - Its reason.
 * @returns The entries.
 */
const unpaired = (side, reason) => ({
  [side]: { unpaired: { reason, verificationOwner: 'intlify_config' } }
})

test('lists the reasons a lone entry fails at entry admission', () => {
  expect([...ENTRY_FAILURES]).toEqual([
    'raw-json-syntax',
    'duplicate-object-member',
    'malformed-encoding',
    'programmatic-entry-snapshot'
  ])
  expect(ENTRY_FAILURES.has('programmatic-call-site')).toBe(false)
})

test('reports Shared evidence beside a lone entry that fails at entry admission', () => {
  const none = expected('blocked', null, [])
  const shared = expected('blocked', { selected: 'app' }, [])
  expect(
    loneEntryProblems('case.json', unpaired('programmatic', 'raw-json-syntax'), { file: none })
  ).toEqual([])
  expect(
    loneEntryProblems('case.json', unpaired('programmatic', 'malformed-encoding'), {
      file: shared
    })
  ).toEqual([
    'case.json: a file-only case left unpaired for malformed-encoding expects Shared evidence for its file entry'
  ])
  expect(
    loneEntryProblems('case.json', unpaired('file', 'programmatic-entry-snapshot'), {
      programmatic: shared
    })
  ).toEqual([
    'case.json: a programmatic-only case left unpaired for programmatic-entry-snapshot expects Shared evidence for its programmatic entry'
  ])
})

test('lets a lone entry beside a call-site sidecar reach its value', () => {
  const shared = expected('checked', { selected: 'app' }, [])
  expect(
    loneEntryProblems('case.json', unpaired('file', 'programmatic-call-site'), {
      programmatic: shared
    })
  ).toEqual([])
  expect(loneEntryProblems('case.json', {}, { file: shared, programmatic: shared })).toEqual([])
  expect(loneEntryProblems('case.json', unpaired('programmatic', 'raw-json-syntax'), {})).toEqual(
    []
  )
})

test('lists the suite canaries', () => {
  expect(CANARIES).toHaveLength(4)
  expect(CANARIES.every(canary => canary.startsWith('intlify-canary-'))).toBe(true)
})

test('finds a canary as given, as its hexadecimal, or as its SHA-256, and no other', () => {
  const [first, second, third, fourth] = [
    'alpha-canary',
    'beta-canary',
    'gamma-canary',
    'delta-canary'
  ]
  const hashed = createHash('sha256').update(second, 'utf8').digest('hex')
  const opaque = Buffer.from(`intlify-file-source.v0:${fourth}`, 'utf8').toString('hex')
  const text = JSON.stringify({
    a: first,
    b: { token: `sha256:${hashed}` },
    c: { 'safe-opaque': opaque }
  })
  expect(heldCanaries(text, [first, second, third, fourth])).toEqual([first, second, fourth])
  expect(heldCanaries('{}', [first])).toEqual([])
})

test('reports each canary an expected outcome holds, as given or as an encoding', () => {
  const hashed = createHash('sha256').update('beta-canary', 'utf8').digest('hex')
  const outcome = { a: 'alpha-canary', b: { token: `sha256:${hashed}` } }
  expect(
    canaryProblems('a.json', outcome, ['alpha-canary', 'beta-canary', 'gamma-canary'])
  ).toEqual([
    'a.json: holds the canary alpha-canary, its hexadecimal, or its SHA-256',
    'a.json: holds the canary beta-canary, its hexadecimal, or its SHA-256'
  ])
  expect(canaryProblems('a.json', { a: CANARIES[3] })).toEqual([
    `a.json: holds the canary ${CANARIES[3]}, its hexadecimal, or its SHA-256`
  ])
  expect(canaryProblems('a.json', { a: 'no-canary' })).toEqual([])
})

test('reads an entry fixture and each body it references as the texts it submits', () => {
  expect(submittedTexts({ identity: 'alpha' }, [{ member: 'beta' }, undefined])).toEqual([
    '{"identity":"alpha"}',
    '{"member":"beta"}',
    'null'
  ])
})

test('finds each canary no submitted text holds, beside one only a referenced body holds', () => {
  const texts = submittedTexts({ identity: 'alpha-canary' }, [{ member: 'beta-canary' }])
  expect(unsubmittedCanaries(texts, ['alpha-canary', 'beta-canary', 'gamma-canary'])).toEqual([
    'gamma-canary'
  ])
  expect(unsubmittedCanaries([], CANARIES)).toEqual(CANARIES)
  expect(unsubmittedCanaries([JSON.stringify(CANARIES)])).toEqual([])
})
