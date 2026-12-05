import { expect, test } from 'vite-plus/test'

import { TWINS, sameSharedResult, sharedTerminalStates, twinProblems } from './suite-resolver.mjs'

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

test('lists the suite twin with its original', () => {
  expect([...TWINS]).toEqual([
    ['015-locale-default-not-in-project-reformatted', '015-locale-default-not-in-project']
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
