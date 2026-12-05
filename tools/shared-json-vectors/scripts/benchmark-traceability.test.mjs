import { readFileSync } from 'node:fs'

import { expect, test } from 'vite-plus/test'

import { BENCHMARK_DOCUMENT, SMOKE, benchmarkSubjects } from './benchmark-traceability.mjs'

const committed = new URL(
  `../../../crates/intlify_config/conformance/${BENCHMARK_DOCUMENT}`,
  import.meta.url
)
const duration = 'cargo bench -p owner --bench smoke -- --validate'
const memory = 'cargo bench -p owner_memory --bench smoke -- --validate'
const smoke = { duration, memory }
const repository = new URL('../../../package.json', import.meta.url)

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
        id: 'phase_two/cost_peak_live_memory',
        boundaries: ['file-boundary/0', 'programmatic-boundary/0'],
        evidence: [memory, 'owner::module::tests::the_peak_is_verified']
      }
    ],
    cases: [
      {
        id: 'operation-one/recipe',
        pairs: ['phase_one/cost_one', 'phase_two/cost_peak_live_memory'],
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
  return benchmarkSubjects(changed, smoke).problems
}

test('gives each pair and each case with its evidence', () => {
  const { pairs, cases, problems } = benchmarkSubjects(document(), smoke)
  expect(problems).toEqual([])
  expect([...pairs.keys()]).toEqual(['phase_one/cost_one', 'phase_two/cost_peak_live_memory'])
  expect(pairs.get('phase_two/cost_peak_live_memory')).toEqual([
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
  expect(benchmarkSubjects({ ...document(), revision: '1' }, smoke).problems).toHaveLength(1)
  expect(benchmarkSubjects({ ...document(), extra: true }, smoke).problems).toHaveLength(1)
  expect(benchmarkSubjects({ revision: '0', pairs: [], cases: [] }, smoke).problems).toEqual([
    'lists no pair or no case'
  ])
  expect(benchmarkSubjects(null, smoke).problems).toHaveLength(1)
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

test('refuses an ID that is no string, though a pattern would read it as one', () => {
  expect(problemsAfter(doc => (doc.pairs[0].id = ['phase_one/cost_one']))).toContain(
    'pair ["phase_one/cost_one"]: is no pair of its form'
  )
  expect(problemsAfter(doc => (doc.cases[1].id = ['operation-one/recipe/bound/exact']))).toEqual([
    'case ["operation-one/recipe/bound/exact"]: is no case of its form'
  ])
})

test('refuses evidence whose commands are not the smoke commands that measure it', () => {
  const tests = ['owner::module::tests::every_case_is_verified']
  for (const { subject, change } of [
    {
      subject: 'pair phase_one/cost_one',
      change: doc =>
        (doc.pairs[0].evidence = [memory, 'owner::module::tests::the_pair_is_verified'])
    },
    {
      subject: 'pair phase_two/cost_peak_live_memory',
      change: doc =>
        (doc.pairs[1].evidence = [duration, 'owner::module::tests::the_peak_is_verified'])
    },
    {
      subject: 'case operation-one/recipe',
      change: doc => (doc.cases[0].evidence = [duration, ...tests])
    },
    {
      subject: 'case operation-one/recipe',
      change: doc => (doc.cases[0].evidence = [memory, ...tests])
    },
    {
      subject: 'case operation-one/recipe/bound/exact',
      change: doc => (doc.cases[1].evidence = [duration, memory, ...tests])
    },
    {
      // Another command as long as the one that measures the pair.
      subject: 'pair phase_one/cost_one',
      change: doc =>
        (doc.pairs[0].evidence = [
          duration.replace('owner', 'other'),
          'owner::module::tests::the_pair_is_verified'
        ])
    }
  ]) {
    // A subject refused for its evidence leaves its pairs or cases with
    // problems of their own.
    expect(problemsAfter(change), String(change)).toContain(
      `${subject}: its evidence names other commands than the smoke commands that measure it`
    )
  }
})

test('tells evidence that names no command from evidence that names others', () => {
  expect(
    problemsAfter(doc => (doc.cases[1].evidence = ['owner::module::tests::every_case_is_verified']))
  ).toEqual(['case operation-one/recipe/bound/exact: its evidence names no command'])
})

test('takes each smoke command from the repository smoke script', () => {
  const { scripts } = JSON.parse(readFileSync(repository, 'utf8'))
  expect(scripts['bench:config:smoke'].split(' && ')).toEqual([SMOKE.duration, SMOKE.memory])
})

test('refuses a pair that measures no case', () => {
  expect(
    problemsAfter(doc => {
      doc.cases[0].pairs = ['phase_one/cost_one']
      doc.cases[0].evidence = [duration, 'owner::module::tests::every_case_is_verified']
    })
  ).toEqual(['pair phase_two/cost_peak_live_memory: measures no case'])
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
