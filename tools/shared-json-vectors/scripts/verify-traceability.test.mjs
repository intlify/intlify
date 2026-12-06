import { spawnSync } from 'node:child_process'
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'

import { expect, test } from 'vite-plus/test'

const conformance = new URL('../../../crates/intlify_config/conformance/', import.meta.url)
const script = fileURLToPath(new URL('./verify-traceability.mjs', import.meta.url))

/**
 * How long a test may take: each runs the checker, which reads every case
 * fixture of the committed suite, so a run grows with the suite.
 */
const CHECKER_RUN = { timeout: 30_000 }

/**
 * Runs the checker over copies of the committed report and benchmark
 * document after a change to them, in a directory removed afterwards.
 *
 * @param change - What to change in the report and the document.
 * @returns The checker's run.
 */
function check(change) {
  const read = name => JSON.parse(readFileSync(new URL(name, conformance), 'utf8'))
  const report = read('traceability-v0.json')
  const document = read('benchmark-traceability-v0.json')
  change(report, document)
  const directory = mkdtempSync(join(tmpdir(), 'traceability-'))
  const write = (name, value) => {
    const path = join(directory, name)
    writeFileSync(path, JSON.stringify(value))
    return path
  }
  try {
    return spawnSync(process.execPath, [script], {
      encoding: 'utf8',
      env: {
        ...process.env,
        TRACEABILITY_REPORT: write('report.json', report),
        BENCHMARK_TRACEABILITY_DOCUMENT: write('document.json', document)
      }
    })
  } finally {
    rmSync(directory, { recursive: true, force: true })
  }
}

test('passes the committed report and document', CHECKER_RUN, () => {
  expect(check(() => {}).status).toBe(0)
})

test('refuses a report with a gap', CHECKER_RUN, () => {
  const run = check(report => {
    // A subject's record taken away and listed as a gap, as the generator
    // lists one.
    const index = report.records.findIndex(record => record.subject.kind === 'relation')
    const [record] = report.records.splice(index, 1)
    report.gaps.push({ kind: record.subject.kind, id: record.subject.id })
    const row = report.summary.find(row => row.kind === record.subject.kind)
    row.mapped -= 1
    row.gaps += 1
  })
  expect(run.status).toBe(1)
  expect(run.stderr).toContain('has no record, and the report must have no gap')
})

test('refuses the implementation class on a subject that is no benchmark one', CHECKER_RUN, () => {
  const run = check(report => {
    const record = report.records.find(record => record.subject.kind === 'check')
    record.classes = [...record.classes, 'implementation-validation']
  })
  expect(run.status).toBe(1)
  expect(run.stderr).toContain("is an implementation's to verify exactly where it is a benchmark's")
})

test('reports a problem of the benchmark document that the report agrees with', CHECKER_RUN, () => {
  const run = check((report, document) => {
    // A pair no case measures, recorded the way the generator records one.
    const pair = { ...document.pairs[0], id: 'extra_phase/extra_cost' }
    document.pairs.push(pair)
    const record = report.records.find(
      record =>
        record.subject.kind === 'benchmark-pair' && record.subject.id === document.pairs[0].id
    )
    report.records.push({ ...record, subject: { kind: 'benchmark-pair', id: pair.id } })
    const row = report.summary.find(row => row.kind === 'benchmark-pair')
    row.subjects += 1
    row.mapped += 1
  })
  expect(run.status).toBe(1)
  expect(run.stderr).toContain('pair extra_phase/extra_cost: measures no case')
})
