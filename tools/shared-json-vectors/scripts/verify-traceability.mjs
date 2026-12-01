/**
 * Check the committed traceability report against the suite and design 015.
 *
 * The Rust crate writes the conformance suite's traceability report beside
 * the Suite Index. This script shares no code with it. It reads the report,
 * the suite, the committed registries and construction-admission body, the
 * Case Schema's boundary precedence, design 015's Decision Log,
 * decision-class table, Coverage inventory, and conditional obligation
 * table, and the implementation evidence list, whose tests and scripts it
 * finds in the repository. It builds its own list of every subject of each
 * kind, and checks that each has exactly one record or one gap, that each
 * record follows 015's rules for its status (D15:3438-3457), that a record
 * is mapped exactly where its own reading of the suite and the list finds
 * evidence, and that the summary counts each kind's records and gaps.
 */

import { readFileSync } from 'node:fs'
import { dirname, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import { isDeepStrictEqual } from 'node:util'

import { repeatsMember } from './strict-json.mjs'

const here = dirname(fileURLToPath(import.meta.url))
const repository = resolve(here, '../../..')
const root = resolve(repository, 'crates/intlify_config/conformance')
const DESIGN = 'design/015-intlify-project-profile-and-locale-policy-design.md'

const KINDS = [
  'decision',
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
  'coverage-item',
  'benchmark-pair',
  'benchmark-case'
]
const NOT_INVENTORIED = ['benchmark-pair', 'benchmark-case']
const SELF = 'intlify_config'
const CLASSES = [
  'resolver-construction',
  'resolver-input-admission',
  'resolver',
  'handoff-vector',
  'conditional-obligation',
  'implementation-validation'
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

// design 015's inventories.
const design = readFileSync(resolve(repository, DESIGN), 'utf8').split('\n')
const decisionClass = new Map()
for (const line of design) {
  const match = /^\| (implementation-measurement|non-resolver) \| (.*) \|$/.exec(line)
  for (const id of match ? match[2].split(', ') : []) {
    decisionClass.set(id, match[1])
  }
}
const decisions = design.flatMap(line => /^\| (015-\d{3}) \|/.exec(line)?.slice(1) ?? [])
// The rows of the table of decisions without a meaningful rejection or
// suppression, whose IDs are in backticks so that no row reads as the
// Decision Log's.
const withoutRejection = new Set()
let inTable = false
for (const line of design) {
  if (line.startsWith('#')) {
    inTable = line === '### Decisions without a meaningful rejection or suppression'
  }
  const match = inTable ? /^\| `(015-\d{3})` \|/.exec(line) : null
  if (match) {
    withoutRejection.add(match[1])
  }
}
const items = design.flatMap(line => /^- `(015-COV-\d{3})`/.exec(line)?.slice(1) ?? [])
const rows = new Map()
for (const line of design) {
  const match = /^\| `(015-(?:XV|AD|HV)-\d{3})` \|/.exec(line)
  if (match) {
    rows.set(match[1], line.match(/015-COV-\d{3}(?:\/[0-9a-z-]+)?/g) ?? [])
  }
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
 * The Coverage inventory references a manifest's traceability names.
 *
 * @param manifest - The manifest.
 * @returns The references.
 */
function coverageNamed(manifest) {
  return manifest.value.traceability?.coverageItemIds ?? []
}
// Each item's parts, `015-COV-NNN/<owner>`, that the obligation table or a
// manifest names; an item with parts is traced by them instead.
const parts = new Set(
  [...rows.values(), ...manifests.map(coverageNamed)]
    .flat()
    .filter(reference => reference.includes('/'))
)
const coverage = items.flatMap(item => {
  const split = [...parts].filter(part => part.startsWith(`${item}/`))
  return split.length > 0 ? split : [item]
})
// A manifest names an inventory item, or the part of one that its own
// owner verifies, never an item traced by its parts; an obligation names
// exactly its row's items.
for (const manifest of manifests) {
  const { array, value } = manifest
  if (
    array === 'conditionalObligations' &&
    !isDeepStrictEqual(coverageNamed(manifest), rows.get(value.id) ?? [])
  ) {
    fail(`manifest ${value.id}: does not name exactly its row's items`)
  }
  for (const reference of coverageNamed(manifest)) {
    const [item, owner] = reference.split('/')
    if (!items.includes(item)) {
      fail(`manifest ${value.id}: names ${reference}, which is no inventory item`)
    } else if (owner !== undefined) {
      if (owner !== (value.verificationOwner ?? SELF)) {
        fail(`manifest ${value.id}: names ${reference}, a part of another owner`)
      }
    } else if ([...parts].some(part => part.startsWith(`${item}/`))) {
      fail(`manifest ${value.id}: names ${reference}, whose parts are traced instead`)
    }
  }
}
// The implementation evidence list (D15:3457): each record's subject and
// the tests and commands that verify it, each one the repository defines.
const LIST = 'implementation-evidence-v0.json'
const LISTED_KINDS = ['decision', 'coverage-item']
const IDENTIFIER = /^[a-z_][a-z0-9_]*$/
const SCRIPT = /^[a-z0-9-]+(?::[a-z0-9-]+)*$/
/**
 * Whether a value is an object of exactly these members.
 *
 * @param value - The value.
 * @param names - The member names.
 * @returns Whether it is.
 */
function closed(value, names) {
  return (
    typeof value === 'object' &&
    value !== null &&
    !Array.isArray(value) &&
    Object.keys(value).length === names.length &&
    names.every(name => Object.hasOwn(value, name))
  )
}
/**
 * Compares two keys, each a string or a list of numbers and strings, item by
 * item, strings by their UTF-8 bytes.
 *
 * @param left - One key.
 * @param right - The other.
 * @returns Their order.
 */
function compareKeys(left, right) {
  const [one, other] = [[left].flat(), [right].flat()]
  for (let at = 0; at < Math.min(one.length, other.length); at += 1) {
    const order = typeof one[at] === 'number' ? one[at] - other[at] : byBytes(one[at], other[at])
    if (order !== 0) {
      return order
    }
  }
  return one.length - other.length
}
/**
 * Whether each key comes after the one before it.
 *
 * @param keys - The keys.
 * @returns Whether they ascend.
 */
function ascending(keys) {
  return keys.every((key, at) => at === 0 || compareKeys(keys[at - 1], key) < 0)
}
/**
 * The text of a file of the repository, or undefined when there is none.
 *
 * @param path - The repository-relative path.
 * @returns The text.
 */
function repositoryText(path) {
  try {
    return readFileSync(resolve(repository, path), 'utf8')
  } catch {
    return undefined
  }
}
/**
 * A line of Rust without its leading whitespace and its visibility.
 *
 * @param line - The line.
 * @returns The rest.
 */
function unqualified(line) {
  return line.trim().replace(/^pub(?:\((?:crate|super)\))? /, '')
}
/**
 * Whether the package in a crate directory's Cargo.toml is that crate.
 *
 * @param crate - The crate.
 * @returns Whether it is.
 */
function isPackage(crate) {
  const lines = (repositoryText(`crates/${crate}/Cargo.toml`) ?? '').split('\n')
  const start = lines.findIndex(line => line.trim() === '[package]')
  const section = start < 0 ? [] : lines.slice(start + 1)
  const end = section.findIndex(line => line.trimStart().startsWith('['))
  return (end < 0 ? section : section.slice(0, end)).some(
    line => line.trim() === `name = "${crate}"`
  )
}
/**
 * Whether Rust source holds, below inline modules opened in their order, a
 * function under #[test] and not #[ignore]: the attributes right above the
 * function, past doc comments, one that spans lines included.
 *
 * @param source - The source.
 * @param inline - The inline modules.
 * @param name - The function.
 * @returns Whether it does.
 */
function holdsTest(source, inline, name) {
  const lines = source.split('\n').map(line => line.trim())
  let from = 0
  for (const module of inline) {
    const at = lines.slice(from).findIndex(line => unqualified(line) === `mod ${module} {`)
    if (at < 0) {
      return false
    }
    from += at + 1
  }
  const at = lines.slice(from).findIndex(line => unqualified(line).startsWith(`fn ${name}(`))
  if (at < 0) {
    return false
  }
  const attributes = []
  let spanning = false
  for (const line of lines.slice(from, from + at).reverse()) {
    if (spanning) {
      if (line.startsWith('#[')) {
        attributes.push(line)
        spanning = false
      }
    } else if (line.startsWith('#[')) {
      attributes.push(line)
    } else if (line.endsWith(']')) {
      spanning = true
    } else if (!line.startsWith('//')) {
      break
    }
  }
  return attributes.includes('#[test]') && !attributes.some(line => line.startsWith('#[ignore'))
}
/**
 * Whether a crate of the repository defines a test: the crate's directory
 * holds its package, and the source file its path reaches from src/lib.rs,
 * through the file modules each file declares and then the inline modules,
 * holds the test's function.
 *
 * @param crate - The crate.
 * @param path - The test's path in the crate.
 * @returns Whether it does.
 */
function definesTest(crate, path) {
  if (!isPackage(crate)) {
    return false
  }
  const modules = path.split('::')
  const name = modules.pop()
  let directory = `crates/${crate}/src`
  let source = repositoryText(`${directory}/lib.rs`)
  const inline = []
  for (const module of modules) {
    if (source === undefined) {
      return false
    }
    if (
      inline.length === 0 &&
      source.split('\n').some(line => unqualified(line) === `mod ${module};`)
    ) {
      source =
        repositoryText(`${directory}/${module}.rs`) ??
        repositoryText(`${directory}/${module}/mod.rs`)
      directory = `${directory}/${module}`
    } else {
      inline.push(module)
    }
  }
  return source !== undefined && holdsTest(source, inline, name)
}
/**
 * Whether a list record has its form: a subject of a kind the list may name
 * with its ID, and tests and commands of their grammars, at least one, each
 * in byte order.
 *
 * @param record - The record.
 * @returns Whether it has.
 */
function isRecord(record) {
  const { subject, tests, commands } = record ?? {}
  return (
    closed(record, ['subject', 'tests', 'commands']) &&
    closed(subject, ['kind', 'id']) &&
    LISTED_KINDS.includes(subject.kind) &&
    typeof subject.id === 'string' &&
    Array.isArray(tests) &&
    Array.isArray(commands) &&
    tests.every(
      test =>
        closed(test, ['crate', 'path']) &&
        typeof test.crate === 'string' &&
        IDENTIFIER.test(test.crate) &&
        typeof test.path === 'string' &&
        test.path.split('::').length >= 2 &&
        test.path.split('::').every(segment => IDENTIFIER.test(segment))
    ) &&
    commands.every(command => typeof command === 'string' && SCRIPT.test(command)) &&
    tests.length + commands.length > 0 &&
    ascending(tests.map(test => [test.crate, test.path])) &&
    ascending(commands)
  )
}
const scripts = new Set(
  Object.keys(JSON.parse(repositoryText('package.json') ?? '{}').scripts ?? {})
)
const list = read(LIST).value
const listed = new Map(LISTED_KINDS.map(kind => [kind, new Map()]))
if (
  !closed(list, ['listRevision', 'records']) ||
  list.listRevision !== '0' ||
  !Array.isArray(list.records)
) {
  fail(`${LIST}: is not exactly listRevision "0" and an array of records`)
}
let previous
for (const [at, record] of (Array.isArray(list.records) ? list.records : []).entries()) {
  if (!isRecord(record)) {
    fail(`${LIST}: record ${at} is not a subject with its tests and commands in order`)
    continue
  }
  const { subject, tests, commands } = record
  const key = [LISTED_KINDS.indexOf(subject.kind), subject.id]
  if (previous !== undefined && compareKeys(previous, key) >= 0) {
    fail(`${LIST}: the records are not in the report's order of their subjects, each once`)
  }
  previous = key
  const named = `${subject.kind}/${subject.id}`
  for (const test of tests) {
    if (!definesTest(test.crate, test.path)) {
      fail(
        `${LIST}: ${named} names the test ${test.crate}::${test.path}, which the implementation does not define`
      )
    }
  }
  for (const command of commands) {
    if (!scripts.has(command)) {
      fail(`${LIST}: ${named} names the script ${command}, which the repository does not define`)
    }
  }
  listed
    .get(subject.kind)
    .set(subject.id, [
      ...tests.map(test => `${test.crate}::${test.path}`),
      ...commands.map(command => `vp run ${command}`)
    ])
}
/**
 * The IDs of the manifests whose traceability lists an ID under a member.
 *
 * @param member - `decisionIds`, `ruleIds`, or `checkIds`.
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
// decisions and the Findings.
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
/**
 * What a manifest is to the decisions it names (D15:3457): a Resolver Case
 * is positive with a `checked` entry and negative with a `blocked` one, an
 * admission case by whether it is accepted, and a construction case by
 * whether it succeeds.
 *
 * @param manifest - The manifest.
 * @returns Whether it is positive and whether it is negative, or undefined
 *   for a Handoff Vector or an obligation, which is no case.
 */
function polarity(manifest) {
  const { array, value } = manifest
  const succeeding = flag => ({ positive: flag === true, negative: flag === false })
  if (array === 'resolverCases') {
    const found = (outcomes.get(value.id) ?? []).map(outcome => outcome.outcome)
    return { positive: found.includes('checked'), negative: found.includes('blocked') }
  }
  if (array === 'resolverInputAdmissionCases') {
    return succeeding(value.expected?.admitted)
  }
  if (array === 'resolverConstructionCases') {
    return succeeding(value.expected?.constructed)
  }
  return undefined
}
// A decision is mapped when this suite verifies a manifest naming it or
// the implementation evidence list gives it a test or command, owned
// elsewhere when one other owner verifies the manifests naming it, and a
// gap when several other owners share them. A resolver-semantic decision
// this suite verifies is a gap, too, until a positive case names it and,
// unless the table lists it, a negative case as well; any case naming a
// listed decision is a positive case of it (D15:3409, 3457).
const decisionOwner = new Map()
for (const id of decisions) {
  const naming = manifests.filter(manifest =>
    manifest.value.traceability?.decisionIds?.includes(id)
  )
  const given = listed.get('decision').get(id) ?? []
  const owners = new Set([
    ...naming.map(manifest => manifest.value.verificationOwner ?? SELF),
    ...(given.length > 0 ? [SELF] : [])
  ])
  const cases = naming.map(polarity).filter(found => found !== undefined)
  const verified = withoutRejection.has(id)
    ? cases.length > 0
    : cases.some(found => found.positive) && cases.some(found => found.negative)
  const settled = owners.has(SELF) ? SELF : owners.size === 1 ? [...owners][0] : undefined
  const owner = settled === SELF && !decisionClass.has(id) && !verified ? undefined : settled
  decisionOwner.set(id, owner)
  expect(
    'decision',
    id,
    owner === undefined ? [] : [...naming.map(manifest => manifest.value.id), ...given]
  )
}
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
const covered = new Map()
for (const manifest of manifests) {
  const { array, value } = manifest
  if (array === 'handoffVectors' || array === 'conditionalObligations') {
    expect(ARRAYS[array], value.id, [value.id])
    continue
  }
  const traces = Object.values(value.traceability ?? {}).some(named => named.length > 0)
  expect('case', value.id, traces ? [value.id, ...(value.traceability.checkIds ?? [])] : [])
  for (const relation of value.relations ?? []) {
    expect('relation', `${value.id}/${relation.kind}/${relation.case}`, [value.id])
    if (typeof relation.class === 'string') {
      covered.set(relation.class, [...(covered.get(relation.class) ?? []), value.id])
    }
  }
}
const obligations = new Map(
  manifests
    .filter(manifest => manifest.array === 'conditionalObligations')
    .map(manifest => [manifest.value.id, manifest.value])
)
const notApplicable = new Map()
for (const [row, named] of rows) {
  for (const subject of named) {
    if (obligations.get(row)?.activationState === 'inactive' && !notApplicable.has(subject)) {
      notApplicable.set(subject, obligations.get(row))
    }
  }
}
// The list names a decision that is not resolver-semantic, which its cases
// verify instead (D15:3409, 3457), and a Coverage inventory subject that no
// inactive obligation's row names.
for (const id of listed.get('decision').keys()) {
  if (!decisions.includes(id)) {
    fail(`${LIST}: decision/${id} is no Accepted Decision of design 015`)
  } else if (!decisionClass.has(id)) {
    fail(`${LIST}: decision/${id} is resolver-semantic, which its cases verify`)
  }
}
for (const id of listed.get('coverage-item').keys()) {
  if (!coverage.includes(id)) {
    fail(`${LIST}: coverage-item/${id} is no Coverage inventory subject`)
  } else if (notApplicable.has(id)) {
    fail(
      `${LIST}: coverage-item/${id} is not applicable while an inactive obligation's row names it`
    )
  }
}
// A subject no inactive obligation names is mapped when this suite
// verifies a manifest naming it or a relation whose class it is, or the
// list gives it a test or command, owned elsewhere when the manifests
// naming it are one other owner's, and a gap otherwise.
const coverageOwner = new Map()
for (const subject of coverage) {
  if (notApplicable.has(subject)) {
    expect('coverage-item', subject, [notApplicable.get(subject).id])
    continue
  }
  const naming = manifests.filter(
    manifest =>
      manifest.array !== 'conditionalObligations' && coverageNamed(manifest).includes(subject)
  )
  const related = covered.get(subject) ?? []
  const given = listed.get('coverage-item').get(subject) ?? []
  const owners = new Set([
    ...naming.map(manifest => manifest.value.verificationOwner ?? SELF),
    ...(related.length > 0 || given.length > 0 ? [SELF] : [])
  ])
  const owner = owners.has(SELF) ? SELF : owners.size === 1 ? [...owners][0] : undefined
  coverageOwner.set(subject, owner)
  expect(
    'coverage-item',
    subject,
    owner === undefined ? [] : [...naming.map(manifest => manifest.value.id), ...related, ...given]
  )
}

// The report.
const report = read('traceability-v0.json').value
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
    fail(`record ${kind}/${id}: does not have classes of 015's vocabulary`)
  }
  if (
    Array.isArray(classes) &&
    classes.includes('implementation-validation') !== (listed.get(kind)?.has(id) === true)
  ) {
    fail(`record ${kind}/${id}: is implementation-validation exactly where the list gives evidence`)
  }
  if (Object.hasOwn(record, 'decisionClass') !== (kind === 'decision')) {
    fail(`record ${kind}/${id}: a decision's record alone names its class`)
  }
  if (
    kind === 'decision' &&
    record.decisionClass !== (decisionClass.get(id) ?? 'resolver-semantic')
  ) {
    fail(`record ${kind}/${id}: does not have its class from 015's table`)
  }
  if (kind === 'decision' && decisionOwner.get(id) !== SELF) {
    if (
      status !== 'owned-elsewhere' ||
      record.reason !== 'verified-by-owner' ||
      record.verificationOwner !== decisionOwner.get(id)
    ) {
      fail(`record ${kind}/${id}: is verified by the one owner of the manifests naming it`)
    }
  } else if (kind === 'handoff-vector') {
    const owner = manifests.find(manifest => manifest.value.id === id)?.value.verificationOwner
    if (
      status !== 'owned-elsewhere' ||
      record.reason !== 'verified-by-owner' ||
      record.verificationOwner !== owner
    ) {
      fail(`record ${kind}/${id}: a vector is verified by its owner`)
    }
  } else if (
    kind === 'conditional-obligation' ||
    (kind === 'coverage-item' && notApplicable.has(id))
  ) {
    const obligation =
      kind === 'conditional-obligation' ? obligations.get(id) : notApplicable.get(id)
    if (
      status !== 'not-applicable' ||
      record.reason !== obligation?.notApplicableReason ||
      record.verificationOwner !== obligation?.verificationOwner
    ) {
      fail(`record ${kind}/${id}: is not applicable with its obligation's reason and owner`)
    }
  } else if (kind === 'coverage-item' && coverageOwner.get(id) !== SELF) {
    if (
      status !== 'owned-elsewhere' ||
      record.reason !== 'verified-by-owner' ||
      record.verificationOwner !== coverageOwner.get(id)
    ) {
      fail(`record ${kind}/${id}: is verified by the one owner of the manifests naming it`)
    }
  } else if (status !== 'mapped' || record.reason !== null || record.verificationOwner !== SELF) {
    fail(`record ${kind}/${id}: is not mapped by this suite`)
  }
}
for (const gap of report.gaps ?? []) {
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
  fail("summary: does not list 015's subject kinds in order")
}
for (const row of summary) {
  if (NOT_INVENTORIED.includes(row.kind)) {
    if (
      !isDeepStrictEqual(row, { kind: row.kind, inventoried: false }) ||
      seen.get(row.kind).size > 0
    ) {
      fail(`summary ${row.kind}: is not inventoried yet`)
    }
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
