/**
 * Check the committed traceability report against the suite.
 *
 * The Rust crate writes the conformance suite's traceability report beside
 * the Suite Index. This script shares no code with it. It reads the report,
 * the suite, the committed registries and construction-admission body, the
 * Case Schema's boundary precedence, and the benchmark's traceability
 * document beside the report. It builds its own list of every subject of
 * each kind, and checks that each has exactly one record or one gap, that
 * each record has the form of its status, that a record is mapped exactly
 * where its own reading of the suite, or of the benchmark's document, finds
 * evidence, that only a benchmark subject is an implementation's to verify,
 * and that the summary counts each kind's records and gaps. The report of
 * the revision-"0" suite has no gap, so a gap fails the check too.
 */

import { readFileSync } from 'node:fs'
import { dirname, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import { isDeepStrictEqual } from 'node:util'

import {
  BENCHMARK_DOCUMENT,
  BENCHMARK_KINDS,
  benchmarkSubjects
} from './benchmark-traceability.mjs'
import { repeatsMember } from './strict-json.mjs'

const here = dirname(fileURLToPath(import.meta.url))
const repository = resolve(here, '../../..')
const root = resolve(repository, 'crates/intlify_config/conformance')

const KINDS = [
  'check',
  'construction-rule',
  'input-admission-rule',
  'construction-reason',
  'boundary-kind',
  'safe-origin-kind',
  'finding-code',
  'finding-reason',
  'registry-member',
  'case',
  'handoff-vector',
  'conditional-obligation',
  'relation',
  'benchmark-pair',
  'benchmark-case'
]
const SELF = 'intlify_config'
const IMPLEMENTATION = 'implementation-validation'
const CLASSES = [
  'resolver-construction',
  'resolver-input-admission',
  'resolver',
  'handoff-vector',
  'conditional-obligation',
  IMPLEMENTATION
]
const ARRAYS = {
  resolverConstructionCases: 'resolver-construction',
  resolverInputAdmissionCases: 'resolver-input-admission',
  resolverCases: 'resolver',
  handoffVectors: 'handoff-vector',
  conditionalObligations: 'conditional-obligation'
}

let failures = 0

/**
 * Compares two strings by their UTF-8 bytes.
 *
 * @param left - One string.
 * @param right - The other.
 * @returns Their order.
 */
function byBytes(left, right) {
  return Buffer.compare(Buffer.from(left), Buffer.from(right))
}

/**
 * Report one failure.
 *
 * @param message - What is wrong.
 */
function fail(message) {
  failures += 1
  console.error(message)
}

/**
 * Read a JSON file below the suite root strictly.
 *
 * @param path - The suite-root-relative path.
 * @returns The bytes and the parsed value.
 */
function read(path) {
  const bytes = readFileSync(resolve(root, path))
  let text
  let value
  try {
    text = new TextDecoder('utf-8', { fatal: true }).decode(bytes)
    value = JSON.parse(text)
  } catch (error) {
    fail(`${path}: is not UTF-8 JSON (${error.message})`)
    process.exit(1)
  }
  if (repeatsMember(text)) {
    fail(`${path}: repeats a member`)
  }
  return { bytes, text, value }
}

/**
 * Every `path` member's string value at any depth of a value.
 *
 * @param value - The value.
 * @param paths - Where to collect them.
 * @returns The paths.
 */
function pathsIn(value, paths = []) {
  if (Array.isArray(value)) {
    value.forEach(item => pathsIn(item, paths))
  } else if (value !== null && typeof value === 'object') {
    for (const [name, member] of Object.entries(value)) {
      if (name === 'path' && typeof member === 'string') {
        paths.push(member)
      } else {
        pathsIn(member, paths)
      }
    }
  }
  return paths
}

/**
 * Every (code, reason) a value holds at any depth, as `code` and
 * `code/reason` strings.
 *
 * @param value - The value.
 * @param found - Where to collect them.
 * @returns The strings.
 */
function findingsIn(value, found = new Set()) {
  if (Array.isArray(value)) {
    value.forEach(item => findingsIn(item, found))
  } else if (value !== null && typeof value === 'object') {
    if (typeof value.code === 'string') {
      found.add(value.code)
      if (typeof value.reason === 'string') {
        found.add(`${value.code}/${value.reason}`)
      }
    }
    Object.values(value).forEach(member => findingsIn(member, found))
  }
  return found
}

// The suite.
const index = read('suite-index-v0.json').value
const manifests = []
for (const [array, kindClass] of Object.entries(ARRAYS)) {
  for (const entry of index[array] ?? []) {
    manifests.push({ array, kindClass, value: read(entry.path).value })
  }
}
/**
 * The IDs of the manifests whose traceability lists an ID under a member.
 *
 * @param member - `ruleIds` or `checkIds`.
 * @param id - The ID.
 * @returns The manifest IDs.
 */
function tracing(member, id) {
  return manifests
    .filter(manifest => manifest.value.traceability?.[member]?.includes(id))
    .map(manifest => manifest.value.id)
}
/**
 * The IDs of one array's manifests that satisfy a predicate.
 *
 * @param array - The Suite Index array.
 * @param predicate - The predicate on a manifest.
 * @returns The manifest IDs.
 */
function casesOf(array, predicate) {
  return manifests
    .filter(manifest => manifest.array === array && predicate(manifest.value))
    .map(manifest => manifest.value.id)
}

// What the report should hold: each subject's evidence, or none for a gap.
const expected = new Map(KINDS.map(kind => [kind, new Map()]))
/**
 * Expect a subject, mapped by this evidence when it has any.
 *
 * @param kind - The subject kind.
 * @param id - The subject ID.
 * @param evidence - The evidence IDs.
 */
function expect(kind, id, evidence) {
  expected.get(kind).set(id, [...new Set(evidence)].sort(byBytes))
}
// Each Resolver Case's expected outcome fixtures, read once for the
// Findings.
const outcomes = new Map(
  manifests
    .filter(manifest => manifest.array === 'resolverCases')
    .map(manifest => [
      manifest.value.id,
      Object.values(manifest.value.entries ?? {})
        .map(entry => entry?.expectedOutcomeFixture?.path)
        .filter(path => typeof path === 'string')
        .map(path => read(path).value)
    ])
)
for (const row of read('registries/check-v0.json').value.rows) {
  expect('check', row.checkId, tracing('checkIds', row.checkId))
}
const body = read('construction/construction-admission-v0.json').value
for (const row of body.failurePrecedence) {
  const rule = `015.construction.${row.component}.${row.check}`
  expect('construction-rule', rule, tracing('ruleIds', rule))
  expect(
    'construction-reason',
    row.reason,
    casesOf(
      'resolverConstructionCases',
      manifest => manifest.expected?.failureReason === row.reason
    )
  )
}
const precedence = read('schemas/case-v0.schema.json').value.failurePrecedence
for (const [kind, kindRows] of Object.entries(precedence)) {
  if (kind === 'resolver-construction') {
    continue
  }
  for (const reason of new Set(kindRows.map(row => row.reason))) {
    const rule = `015.input-admission.${kind}.${reason}`
    expect('input-admission-rule', rule, tracing('ruleIds', rule))
  }
  const cases = casesOf('resolverInputAdmissionCases', manifest => manifest.boundaryKind === kind)
  const admitted = flag =>
    manifests.some(
      manifest => cases.includes(manifest.value.id) && manifest.value.expected?.admitted === flag
    )
  expect('boundary-kind', kind, admitted(true) && admitted(false) ? cases : [])
}
/**
 * Every string a value holds where an origin is held: an `origin`,
 * `candidate`, or `slot` value, each value of an `origins` object, and each
 * member's name.
 *
 * @param value - The value.
 * @param held - Where to collect them.
 * @returns The strings.
 */
function originsIn(value, held = new Set()) {
  if (Array.isArray(value)) {
    value.forEach(item => originsIn(item, held))
  } else if (value !== null && typeof value === 'object') {
    for (const [name, member] of Object.entries(value)) {
      held.add(name)
      if (['origin', 'candidate', 'slot'].includes(name) && typeof member === 'string') {
        held.add(member)
      } else if (name === 'origins' && member !== null && typeof member === 'object') {
        Object.values(member)
          .filter(origin => typeof origin === 'string')
          .forEach(origin => held.add(origin))
      } else {
        originsIn(member, held)
      }
    }
  }
  return held
}
const fixtures = manifests
  .filter(manifest => ['resolverCases', 'resolverInputAdmissionCases'].includes(manifest.array))
  .flatMap(manifest => {
    return pathsIn(manifest.value).map(path => {
      let held = new Set()
      try {
        held = originsIn(JSON.parse(readFileSync(resolve(root, path), 'utf8')))
      } catch {
        // A raw input that is not JSON holds no origin.
      }
      return { id: manifest.value.id, held }
    })
  })
for (const row of read('registries/safe-origin-kind-v0.json').value.rows) {
  expect(
    'safe-origin-kind',
    row.id,
    fixtures.filter(fixture => fixture.held.has(row.id)).map(fixture => fixture.id)
  )
}
const findings = [...outcomes].map(([id, fixtures]) => ({ id, found: findingsIn(fixtures) }))
for (const row of read('registries/finding-v0.json').value.rows) {
  const by = key => findings.filter(finding => finding.found.has(key)).map(finding => finding.id)
  expect('finding-code', row.code, by(row.code))
  for (const reason of row.allowedReasons ?? []) {
    expect('finding-reason', `${row.code}/${reason}`, by(`${row.code}/${reason}`))
  }
}
const constructing = casesOf(
  'resolverConstructionCases',
  manifest => manifest.expected?.constructed === true
)
for (const role of Object.keys(read('registries/package-v0.json').value.members)) {
  expect('registry-member', role, constructing)
}
for (const manifest of manifests) {
  const { array, value } = manifest
  if (array === 'handoffVectors' || array === 'conditionalObligations') {
    expect(ARRAYS[array], value.id, [value.id])
    continue
  }
  // A case is traced through its own manifest, which the Suite Index lists
  // and the harness runs, and through the checks it names.
  expect('case', value.id, [value.id, ...(value.traceability?.checkIds ?? [])])
  for (const relation of value.relations ?? []) {
    expect('relation', `${value.id}/${relation.kind}/${relation.case}`, [value.id])
  }
}
const obligations = new Map(
  manifests
    .filter(manifest => manifest.array === 'conditionalObligations')
    .map(manifest => [manifest.value.id, manifest.value])
)
// The benchmark's pairs and cases, each with the tests and commands its
// document names.
const benchmark = benchmarkSubjects(
  read(process.env.BENCHMARK_TRACEABILITY_DOCUMENT ?? BENCHMARK_DOCUMENT).value
)
benchmark.problems.forEach(problem => fail(`${BENCHMARK_DOCUMENT}: ${problem}`))
for (const [id, evidence] of benchmark.pairs) {
  expect('benchmark-pair', id, evidence)
}
for (const [id, evidence] of benchmark.cases) {
  expect('benchmark-case', id, evidence)
}

// The report.
const report = read(process.env.TRACEABILITY_REPORT ?? 'traceability-v0.json').value
const seen = new Map(KINDS.map(kind => [kind, new Map()]))
for (const record of report.records ?? []) {
  const { kind, id } = record.subject ?? {}
  const of = seen.get(kind)
  if (of === undefined || of.has(id)) {
    fail(`record ${kind}/${id}: is of no kind or repeats a subject`)
    continue
  }
  of.set(id, record)
  const want = expected.get(kind).get(id)
  const evidence = [...(record.evidence ?? [])].sort(byBytes)
  const status = record.verificationStatus
  const classes = record.classes
  if (want === undefined || want.length === 0 || !isDeepStrictEqual(evidence, want)) {
    fail(`record ${kind}/${id}: does not have the evidence the suite gives it`)
  }
  if (
    !Array.isArray(classes) ||
    classes.length === 0 ||
    new Set(classes).size !== classes.length ||
    !classes.every(name => CLASSES.includes(name))
  ) {
    fail(`record ${kind}/${id}: does not have classes of the report's vocabulary`)
  }
  if (kind === 'case') {
    const kindClass = manifests.find(manifest => manifest.value.id === id)?.kindClass
    if (!isDeepStrictEqual(classes, [kindClass])) {
      fail(`record ${kind}/${id}: does not have the class of its manifest's kind`)
    }
  }
  // An implementation test or command verifies a benchmark subject, and
  // nothing else.
  if (
    BENCHMARK_KINDS.includes(kind)
      ? !isDeepStrictEqual(classes, [IMPLEMENTATION])
      : Array.isArray(classes) && classes.includes(IMPLEMENTATION)
  ) {
    fail(`record ${kind}/${id}: is an implementation's to verify exactly where it is a benchmark's`)
  }
  if (kind === 'handoff-vector') {
    const owner = manifests.find(manifest => manifest.value.id === id)?.value.verificationOwner
    if (
      status !== 'owned-elsewhere' ||
      record.reason !== 'verified-by-owner' ||
      record.verificationOwner !== owner
    ) {
      fail(`record ${kind}/${id}: a vector is verified by its owner`)
    }
  } else if (kind === 'conditional-obligation') {
    const obligation = obligations.get(id)
    if (
      status !== 'not-applicable' ||
      record.reason !== obligation?.notApplicableReason ||
      record.verificationOwner !== obligation?.verificationOwner
    ) {
      fail(`record ${kind}/${id}: is not applicable with its obligation's reason and owner`)
    }
  } else if (status !== 'mapped' || record.reason !== null || record.verificationOwner !== SELF) {
    fail(`record ${kind}/${id}: is not mapped by this suite`)
  }
}
for (const gap of report.gaps ?? []) {
  // Revision "0" is zero-gap: every subject has its record.
  fail(`gap ${gap.kind}/${gap.id}: has no record, and the report must have no gap`)
  const of = seen.get(gap.kind)
  if (of === undefined || of.has(gap.id)) {
    fail(`gap ${gap.kind}/${gap.id}: is of no kind or repeats a subject`)
    continue
  }
  of.set(gap.id, null)
  if (expected.get(gap.kind).get(gap.id)?.length !== 0) {
    fail(`gap ${gap.kind}/${gap.id}: has evidence or is no subject`)
  }
}
const summary = report.summary ?? []
if (
  !isDeepStrictEqual(
    summary.map(row => row.kind),
    KINDS
  )
) {
  fail("summary: does not list the report's subject kinds in order")
}
for (const row of summary) {
  if (!seen.has(row.kind)) {
    continue
  }
  const held = [...seen.get(row.kind).values()]
  const count = status => held.filter(record => record?.verificationStatus === status).length
  const want = {
    kind: row.kind,
    inventoried: true,
    subjects: expected.get(row.kind).size,
    mapped: count('mapped'),
    notApplicable: count('not-applicable'),
    ownedElsewhere: count('owned-elsewhere'),
    gaps: held.filter(record => record === null).length
  }
  if (!isDeepStrictEqual(row, want) || held.length !== expected.get(row.kind).size) {
    fail(`summary ${row.kind}: does not count every subject once`)
  }
}

if (failures > 0) {
  process.exit(1)
}
const counted = summary.filter(row => row.inventoried)
console.log(
  `traceability report agrees: ${counted.map(row => `${row.subjects} ${row.kind}`).join(', ')}; ${counted.reduce((gaps, row) => gaps + row.gaps, 0)} gaps`
)
