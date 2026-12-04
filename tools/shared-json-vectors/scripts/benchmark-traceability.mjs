/**
 * Read the benchmark's traceability document for the traceability report.
 *
 * The Rust crate's measurement support writes the document beside the
 * report. This module shares no code with it. The document lists each active
 * phase/cost pair of the benchmark by `<phase>/<cost>`, with the interval
 * boundaries that measure it, and each case of the Workload Profile by its
 * ID, with the pairs that measure it; each with its evidence, the
 * implementation tests and commands that verify it. The report holds one
 * `benchmark-pair` and one `benchmark-case` subject for each, which this
 * module gives with its evidence, beside what is wrong with the document.
 */

/** Where the document is committed below the suite root. */
export const BENCHMARK_DOCUMENT = 'benchmark-traceability-v0.json'

/** The report's subject kinds the document gives. */
export const BENCHMARK_KINDS = ['benchmark-pair', 'benchmark-case']

const PAIR_ID = /^[a-z][a-z0-9_]*\/[a-z][a-z0-9_]*$/
const BOUNDARY_ID = /^[a-z][a-z0-9-]*\/\d+$/
const CASE_ID = /^[a-z0-9-]+(?:\/[a-z0-9-]+)+$/
const TEST_PATH = /^[a-z][a-z0-9_]*(?:::[a-z_][a-z0-9_]*)+$/
const COMMAND = /^(?:cargo|vp) [\x20-\x7E]+$/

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
 * Whether a value is an object with exactly these members.
 *
 * @param value - The value.
 * @param members - The member names.
 * @returns Whether it is.
 */
function hasMembers(value, members) {
  return (
    value !== null &&
    typeof value === 'object' &&
    !Array.isArray(value) &&
    Object.keys(value).length === members.length &&
    members.every(member => Object.hasOwn(value, member))
  )
}

/**
 * Whether a value is a nonempty array of distinct strings that a predicate
 * accepts.
 *
 * @param value - The value.
 * @param accepts - The predicate on each string.
 * @returns Whether it is.
 */
function isList(value, accepts) {
  return (
    Array.isArray(value) &&
    value.length > 0 &&
    value.every(item => typeof item === 'string' && accepts(item)) &&
    new Set(value).size === value.length
  )
}

/**
 * What is wrong with one subject's evidence: it is a nonempty list of
 * distinct test paths and commands in UTF-8 byte order, with at least one
 * command, the smoke command that measures the subject.
 *
 * @param evidence - The evidence.
 * @returns What is wrong, or nothing.
 */
function evidenceProblem(evidence) {
  if (!isList(evidence, item => TEST_PATH.test(item) || COMMAND.test(item))) {
    return 'is no list of distinct test paths and commands'
  }
  if (!evidence.every((item, index) => index === 0 || byBytes(evidence[index - 1], item) < 0)) {
    return 'is not in byte order'
  }
  if (!evidence.some(item => COMMAND.test(item))) {
    return 'names no command'
  }
  return undefined
}

/**
 * The benchmark subjects a document gives the report, and what is wrong
 * with it.
 *
 * Each pair is a `<phase>/<cost>` ID that some boundary measures and some
 * case is measured by, and each case a Workload Profile ID that listed pairs
 * measure; each ID is listed once, and each has its evidence.
 *
 * @param document - The parsed document.
 * @returns Each pair's and each case's evidence by its ID, and the problems.
 */
export function benchmarkSubjects(document) {
  const pairs = new Map()
  const cases = new Map()
  const problems = []
  if (!hasMembers(document, ['revision', 'pairs', 'cases']) || document.revision !== '0') {
    problems.push('is no revision-"0" document of pairs and cases')
    return { pairs, cases, problems }
  }
  for (const pair of Array.isArray(document.pairs) ? document.pairs : []) {
    const id = pair?.id
    if (!hasMembers(pair, ['id', 'boundaries', 'evidence']) || !PAIR_ID.test(id)) {
      problems.push(`pair ${id}: is no pair of its form`)
    } else if (pairs.has(id)) {
      problems.push(`pair ${id}: is listed twice`)
    } else if (!isList(pair.boundaries, item => BOUNDARY_ID.test(item))) {
      problems.push(`pair ${id}: is measured by no boundary`)
    } else if (evidenceProblem(pair.evidence)) {
      problems.push(`pair ${id}: its evidence ${evidenceProblem(pair.evidence)}`)
    } else {
      pairs.set(id, pair.evidence)
    }
  }
  const measuring = new Set()
  for (const row of Array.isArray(document.cases) ? document.cases : []) {
    const id = row?.id
    if (!hasMembers(row, ['id', 'pairs', 'evidence']) || !CASE_ID.test(id)) {
      problems.push(`case ${id}: is no case of its form`)
    } else if (cases.has(id)) {
      problems.push(`case ${id}: is listed twice`)
    } else if (!isList(row.pairs, pair => pairs.has(pair))) {
      problems.push(`case ${id}: is measured by no pair the document lists`)
    } else if (evidenceProblem(row.evidence)) {
      problems.push(`case ${id}: its evidence ${evidenceProblem(row.evidence)}`)
    } else {
      row.pairs.forEach(pair => measuring.add(pair))
      cases.set(id, row.evidence)
    }
  }
  if (pairs.size === 0 || cases.size === 0) {
    problems.push('lists no pair or no case')
  }
  for (const id of pairs.keys()) {
    if (!measuring.has(id)) {
      problems.push(`pair ${id}: measures no case`)
    }
  }
  return { pairs, cases, problems }
}
