import { readFileSync } from 'node:fs'

import { expect, test } from 'vite-plus/test'

import { BENCHMARK_DOCUMENT, benchmarkSubjects } from './benchmark-traceability.mjs'

const committed = new URL(
  `../../../crates/intlify_config/conformance/${BENCHMARK_DOCUMENT}`,
  import.meta.url
)
const duration = 'cargo bench -p owner --bench smoke -- --validate'
const memory = 'cargo bench -p owner_memory --bench smoke -- --validate'

/**
 * A document of two pairs, one measured by duration and one by memory, and
 * two cases, one measured by both.
 *
 * @returns The document.
 */
function document() {
  return {
    revision: '0',
    pairs: [
      {
        id: 'phase_one/cost_one',
        boundaries: ['first-boundary/0'],
        evidence: [duration, 'owner::module::tests::the_pair_is_verified']
      },
      {
        id: 'phase_two/cost_two',
        boundaries: ['file-boundary/0', 'programmatic-boundary/0'],
        evidence: [memory, 'owner::module::tests::the_peak_is_verified']
      }
    ],
    cases: [
      {
        id: 'operation-one/recipe',
        pairs: ['phase_one/cost_one', 'phase_two/cost_two'],
        evidence: [duration, memory, 'owner::module::tests::every_case_is_verified']
      },
      {
        id: 'operation-one/recipe/bound/exact',
        pairs: ['phase_one/cost_one'],
        evidence: [duration, 'owner::module::tests::every_case_is_verified']
      }
    ]
  }
}

/**
 * The problems of the document after a change.
 *
 * @param change - What to change in a fresh document.
 * @returns The problems.
 */
function problemsAfter(change) {
  const changed = document()
  change(changed)
  return benchmarkSubjects(changed).problems
}

test('gives each pair and each case with its evidence', () => {
  const { pairs, cases, problems } = benchmarkSubjects(document())
  expect(problems).toEqual([])
  expect([...pairs.keys()]).toEqual(['phase_one/cost_one', 'phase_two/cost_two'])
  expect(pairs.get('phase_two/cost_two')).toEqual([
    memory,
    'owner::module::tests::the_peak_is_verified'
  ])
  expect([...cases.keys()]).toEqual(['operation-one/recipe', 'operation-one/recipe/bound/exact'])
  expect(cases.get('operation-one/recipe')).toEqual([
    duration,
    memory,
    'owner::module::tests::every_case_is_verified'
  ])
})

test('refuses a document of another revision or form', () => {
  expect(benchmarkSubjects({ ...document(), revision: '1' }).problems).toHaveLength(1)
  expect(benchmarkSubjects({ ...document(), extra: true }).problems).toHaveLength(1)
  expect(benchmarkSubjects({ revision: '0', pairs: [], cases: [] }).problems).toEqual([
    'lists no pair or no case'
  ])
  expect(benchmarkSubjects(null).problems).toHaveLength(1)
})

test('refuses a pair out of its form, repeated, or measured by no boundary', () => {
  for (const change of [
    doc => (doc.pairs[0].id = 'phase-one/cost'),
    doc => (doc.pairs[0].id = 'phase_one'),
    doc => (doc.pairs[0].extra = true),
    doc => (doc.pairs[0].boundaries = []),
    doc => (doc.pairs[0].boundaries = ['first-boundary']),
    doc => (doc.pairs[1].boundaries = ['file-boundary/0', 'file-boundary/0']),
    doc => doc.pairs.push(structuredClone(doc.pairs[0]))
  ]) {
    expect(problemsAfter(change).length, String(change)).toBeGreaterThan(0)
  }
})

test('refuses a case out of its form, repeated, or of a pair not listed', () => {
  for (const change of [
    doc => (doc.cases[0].id = 'operation-one'),
    doc => (doc.cases[0].id = 'Operation/recipe'),
    doc => delete doc.cases[0].pairs,
    doc => (doc.cases[0].pairs = []),
    doc => (doc.cases[0].pairs = ['phase_one/unlisted']),
    doc => (doc.cases[1].pairs = ['phase_one/cost_one', 'phase_one/unlisted']),
    doc => doc.cases.push(structuredClone(doc.cases[1]))
  ]) {
    expect(problemsAfter(change).length, String(change)).toBeGreaterThan(0)
  }
})

test('refuses evidence that is empty, repeated, out of byte order, of no form, or with no command', () => {
  for (const change of [
    doc => (doc.pairs[0].evidence = []),
    doc => (doc.pairs[0].evidence = [duration, duration]),
    doc => doc.pairs[0].evidence.reverse(),
    doc => (doc.pairs[0].evidence = [duration, 'not a test path']),
    doc => (doc.pairs[0].evidence = [duration, 'owner']),
    doc => (doc.cases[1].evidence = ['owner::module::tests::every_case_is_verified']),
    doc => (doc.cases[1].evidence = 'owner::module::tests::every_case_is_verified')
  ]) {
    expect(problemsAfter(change).length, String(change)).toBeGreaterThan(0)
  }
})

test('refuses a pair that measures no case', () => {
  expect(
    problemsAfter(doc => {
      doc.cases[0].pairs = ['phase_one/cost_one']
      doc.cases[0].evidence = [duration, 'owner::module::tests::every_case_is_verified']
    })
  ).toEqual(['pair phase_two/cost_two: measures no case'])
})

test('orders evidence by its UTF-8 bytes, not by locale', () => {
  const paths = [
    'owner::module::tests::the_pair_is_verified',
    'owner::module_tests::the_pair_is_verified'
  ]
  expect(problemsAfter(doc => (doc.pairs[0].evidence = [duration, ...paths]))).toEqual([])
  expect(
    problemsAfter(doc => (doc.pairs[0].evidence = [duration, ...paths.toReversed()])).length
  ).toBeGreaterThan(0)
})

test('reads the committed document without a problem', () => {
  const { pairs, cases, problems } = benchmarkSubjects(JSON.parse(readFileSync(committed, 'utf8')))
  expect(problems).toEqual([])
  expect(pairs.size).toBeGreaterThan(0)
  expect(cases.size).toBeGreaterThan(0)
})
