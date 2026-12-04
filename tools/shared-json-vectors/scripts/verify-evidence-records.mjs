/**
 * Check the committed Evidence record vectors against this implementation.
 *
 * The Rust crate checks that it reproduces each frozen preimage and digest of
 * `fixtures/evidence-records/vectors.json`: the source revisions of both
 * revision domains, the subject and evidence Redacted tokens, and the
 * accounting view of each ordinary record kind. This script shares no code with
 * it. It frames each source revision and token record from design 015's field
 * framing and design 017's canonical value framing, writes each accounting view
 * from design 015's rules, and takes from the committed Check and Finding
 * Registries only each row's owning scope, subject-key strategy, content
 * projection, severity, and blocking state. The committed vectors must be
 * exactly what it computes. It does not read the design document.
 */

import { createHash } from 'node:crypto'
import { readFileSync } from 'node:fs'
import { dirname, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import { isDeepStrictEqual } from 'node:util'

import { encode } from './framing.mjs'

const here = dirname(fileURLToPath(import.meta.url))
const crate = resolve(here, '../../../crates/intlify_config')
const vectorsPath = resolve(crate, 'fixtures/evidence-records/vectors.json')
const checksPath = resolve(crate, 'conformance/registries/check-v0.json')
const findingsPath = resolve(crate, 'conformance/registries/finding-v0.json')

/** The Profile Specification a token and a Finding Key name. */
const SPECIFICATION = 'intlify-project-profile'
const REVISION = '0'

/** The domains of the subject and evidence token records. */
const SUBJECT_DOMAIN = 'intlify.project-profile.subject'
const EVIDENCE_DOMAIN = 'intlify.project-profile.evidence'

/** The two source-revision domains. */
const FILE_DOMAIN = 'intlify.project-profile.file-source-revision.v0'
const CALL_SITE_DOMAIN = 'intlify.project-profile.call-site-source-revision.v0'

/** The file entry's source identity, which the accounting views name. */
const FILE_IDENTITY = 'intlify-file-source.v0:storefront/intlify.config.json'

/** The families of the vectors, beside their note. */
const FAMILIES = ['sourceRevisions', 'subjectTokens', 'evidenceTokens', 'accountingViews']

/**
 * Encode an unsigned 64-bit length, big-endian.
 *
 * @param value - The length to encode.
 * @returns The eight bytes.
 */
function u64(value) {
  const bytes = Buffer.alloc(8)
  bytes.writeBigUInt64BE(BigInt(value))
  return bytes
}

/**
 * Frame one field as its one-byte tag, its byte length, and its bytes.
 *
 * @param tag - The field's tag.
 * @param payload - The field's bytes.
 * @returns The frame.
 */
function frame(tag, payload) {
  return Buffer.concat([Buffer.from([tag]), u64(payload.length), payload])
}

/**
 * The `sha256:` presentation of the SHA-256 of some bytes.
 *
 * @param bytes - The bytes to hash.
 * @returns The presentation.
 */
function sha(bytes) {
  return `sha256:${createHash('sha256').update(bytes).digest('hex')}`
}

/**
 * Design 015's field framing of a token record: each text field framed under
 * its position from one, then the canonical bytes of the projected value
 * framed under the next position.
 *
 * @param values - The text fields in their order.
 * @param projected - The projected value.
 * @returns The framed fields.
 */
function fields(values, projected) {
  const framed = values.map((value, index) => frame(index + 1, Buffer.from(value, 'utf8')))
  return Buffer.concat([...framed, frame(values.length + 1, encode(projected))])
}

/**
 * The owning scope, subject-key strategy, and content projection that every
 * Check Registry row of a phase and subject kind shares.
 *
 * @param checks - The Check Registry's rows.
 * @param phase - The phase.
 * @param kind - The subject kind.
 * @returns The scope, the strategy, and the projection.
 */
function shape(checks, phase, kind) {
  const rows = checks.filter(row => row.phaseId === phase && row.subjectKind === kind)
  const shapes = new Set(
    rows.map(row =>
      JSON.stringify([row.owningScope, row.subjectKeyStrategy, row.subjectContentProjection])
    )
  )
  if (shapes.size !== 1) {
    throw new Error(`${phase} ${kind}: ${shapes.size} subject shapes, not one`)
  }
  return JSON.parse([...shapes][0])
}

/**
 * The preimage of a subject token.
 *
 * @param checks - The Check Registry's rows.
 * @param phase - The phase.
 * @param kind - The subject kind.
 * @param projected - The subject's projected value.
 * @returns The preimage.
 */
function subjectPreimage(checks, phase, kind, projected) {
  const [scope, strategy, projection] = shape(checks, phase, kind)
  return Buffer.concat([
    Buffer.from(SUBJECT_DOMAIN, 'utf8'),
    fields([SPECIFICATION, REVISION, phase, kind, scope, strategy, projection], projected)
  ])
}

/**
 * The preimage of an evidence token.
 *
 * @param kind - The evidence kind.
 * @param origin - The Safe Origin Kind.
 * @param projected - The redacted structure.
 * @returns The preimage.
 */
function evidencePreimage(kind, origin, projected) {
  return Buffer.concat([
    Buffer.from(EVIDENCE_DOMAIN, 'utf8'),
    fields([SPECIFICATION, REVISION, kind, origin, 'redacted-structure'], projected)
  ])
}

/**
 * A projected value under its parent.
 *
 * @param of - The parent's projected value.
 * @param subject - The projected value under it.
 * @returns The projected value.
 */
const parent = (of, subject) => ({ parent: of, subject })

/**
 * A projected identity.
 *
 * @param value - The identity's value.
 * @returns The projected value.
 */
const identity = value => ({ identity: value })

/**
 * A projected content key of one JSON type.
 *
 * @param type - The JSON type.
 * @returns The projected value.
 */
const content = type => ({ content: { type } })

const TRUST = {
  kind: 'trust-policy',
  identity: 'trust',
  revision: '1',
  specificationRevision: '0'
}
const RELATION = identity({ server: 'ssr', client: 'web' })
const SITE = identity('site')
const JA = identity('ja')
const EN = identity('en')

/**
 * Each test subject, by name, phase, subject kind, and projected value: every
 * key strategy and projection, every compound identity view, and a content
 * key of each JSON type a collection member can have, which holds no number.
 *
 * @type {Array<[string, string, string, unknown]>}
 */
const SUBJECTS = [
  ['singleton', 'specification-admission', 'vocabulary', 'vocabulary'],
  ['logical-field', 'project-identity-resolution', 'declaration-field', ['projectId']],
  ['identity', 'locale-resolution', 'requested-locale', EN],
  ['content', 'locale-resolution', 'requested-locale', content('string')],
  ['semantic-position', 'locale-policy-resolution', 'fallback-candidate', parent(JA, '0')],
  ['fallback-literal', 'locale-policy-resolution', 'fallback-literal', parent(JA, EN)],
  [
    'fallback-intent-source',
    'locale-policy-resolution',
    'fallback-intent-source',
    parent(JA, identity({ kind: 'intent-source-locale' }))
  ],
  [
    'negotiation-destination',
    'locale-policy-resolution',
    'negotiation-destination',
    parent(EN, identity('fr'))
  ],
  [
    'coverage-domain',
    'locale-policy-resolution',
    'coverage-domain',
    identity({ locales: ['en', 'fr'], surfaceClasses: ['nav'] })
  ],
  [
    'coverage-cell',
    'locale-policy-resolution',
    'coverage-cell',
    identity({ locale: 'en', surfaceClass: 'nav' })
  ],
  ['collection-member', 'artifact-reference-resolution', 'collection-member', identity(TRUST)],
  ['collection-group', 'artifact-reference-resolution', 'collection-group', identity(TRUST)],
  ['group-member', 'group-resolution', 'group-member', parent(SITE, identity('web'))],
  ['hydration-relation', 'hydration-validation', 'relation', parent(SITE, RELATION)],
  [
    'hydration-relation-content',
    'hydration-validation',
    'relation',
    parent(SITE, content('object'))
  ],
  [
    'hydration-endpoint',
    'hydration-validation',
    'relation-endpoint',
    parent(parent(SITE, RELATION), ['server'])
  ],
  ['hydration-roles', 'hydration-validation', 'roles', parent(SITE, identity('web'))],
  ['member-null', 'artifact-reference-resolution', 'collection-member', content('null')],
  ['member-boolean', 'artifact-reference-resolution', 'collection-member', content('boolean')],
  ['member-string', 'artifact-reference-resolution', 'collection-member', content('string')],
  ['member-array', 'artifact-reference-resolution', 'collection-member', content('array')],
  ['member-object', 'artifact-reference-resolution', 'collection-member', content('object')]
]

/**
 * Every pair of a token kind and a Safe Origin Kind that can carry it, and the
 * selector's safe facts of every JSON type.
 *
 * @type {Array<[string, string, unknown]>}
 */
const EVIDENCE = [
  ['source-identity', 'configuration-file', { domain: 'intlify-file-source.v0' }],
  ['source-identity', 'configuration-programmatic', { domain: 'intlify-programmatic-entry.v0' }],
  ['logical-input-path-member', 'configuration-file', { type: 'string' }],
  ['logical-input-path-member', 'configuration-programmatic', { type: 'string' }],
  ['value-path-member', 'configuration-file', { type: 'string' }],
  ['value-path-member', 'configuration-programmatic', { type: 'string' }],
  ['resolver-input-component-key', 'intent-surface-class-vocabulary', { type: 'string' }],
  ['resolver-input-component-key', 'profile-resolution-artifact-collection', { type: 'object' }],
  ['resolver-input-component-key', 'profile-resolution-artifact-collection', { type: 'string' }],
  ['profile-selector', 'profile-selector-cli', { type: 'string', length: { exact: '12' } }],
  ['profile-selector', 'profile-selector-cli', { type: 'null' }],
  ['profile-selector', 'profile-selector-cli', { type: 'boolean' }],
  ['profile-selector', 'profile-selector-cli', { type: 'number' }],
  ['profile-selector', 'profile-selector-cli', { type: 'array' }],
  ['profile-selector', 'profile-selector-cli', { type: 'object' }],
  ['profile-selector', 'profile-selector-programmatic', { type: 'string', length: 'over-limit' }]
]

/** Subject tokens the crate pinned before the vectors were frozen. */
const PINNED = {
  singleton: '33db40b6ca29583cfa4f0593235495fbe2246d5e162654e5b18e7f792706c1c5',
  'logical-field': '84ca38c73c8a7a23874e0b9ea1bac0939ad6703113e36ccad00aa51500619cb4',
  identity: 'e35e4a12d32518f6b6381c1e067c9a72413635878e1d45cea653102676711227',
  content: 'ac7304d853d1a86b4cb42389ca5415bbe64ea2c7d2fbbc1422f84d0b38d06b4c',
  'semantic-position': 'ed7326bc60a7b7d3407804f65f89a44c2402f89ab04d869fb28b57085aa92bd2',
  'collection-group': 'f1b044b7fb363e23ba9dbb6ff6bc10b958b89a3ac8b3051336ee9fd0e5230cc5'
}

/**
 * The accounting view of each of the twelve ordinary record kinds, each as
 * its kind, its owner unit, and the record's view.
 *
 * @param checks - The Check Registry's rows.
 * @param findings - The Finding
 * Registry's rows by code.
 * @returns The views.
 */
function accountingViews(checks, findings) {
  const unit = (phase, kind, projected, check) => {
    const owned = checks.some(
      row => row.checkId === check && row.phaseId === phase && row.subjectKind === kind
    )
    if (!owned) {
      throw new Error(`${check}: no row of ${phase} and ${kind}`)
    }
    const subject = { token: sha(subjectPreimage(checks, phase, kind, projected)) }
    return { phase, subjectKind: kind, subject, check }
  }
  const findingKey = (owner, code, reason) => ({
    specification: { identity: SPECIFICATION, revision: REVISION },
    phase: owner.phase,
    check: owner.check,
    code,
    subject: owner.subject,
    ...(reason === undefined ? {} : { reason })
  })
  const finding = (owner, code) => {
    const row = findings.get(code)
    if (row?.suggestionKind !== 'none') {
      throw new Error(`${code}: not a Finding without a suggestion`)
    }
    return { key: findingKey(owner, code), severity: row.severity, blocking: row.blocking }
  }
  const complete = 'complete-input'
  const entry = 'entry-admission'
  const unique = unit(entry, complete, complete, 'entry.input.unique-members')
  const nodes = unit(entry, complete, complete, 'entry.input.within-nodes')
  const compatible = unit(entry, complete, complete, 'entry.input.json-compatible')
  const table = unit(
    'locale-policy-resolution',
    'coverage-table',
    'coverage-table',
    'coverage.table.complete'
  )
  const surface = unit(
    'locale-policy-resolution',
    'coverage-surface-class',
    parent(content('object'), content('string')),
    'coverage.surface-class.vocabulary-member'
  )
  const dependencies = unit(
    entry,
    'entry-dependencies',
    'entry-dependencies',
    'dependency.entry.established-slots'
  )
  const target = unit(
    'target-resolution',
    'target',
    identity('browser'),
    'target.requested-locales.directed'
  )
  const member = unit(
    'group-resolution',
    'group-member',
    parent(identity('web'), identity('browser')),
    'group.member.known'
  )
  const specification = unit(
    'structural-admission',
    'profile-specification-dependency',
    'profile-specification-dependency',
    'dependency.profile-specification.established'
  )
  const materialized = unit(
    'structural-admission',
    'materialized-dependencies',
    'materialized-dependencies',
    'dependency.materialized.established-slots'
  )
  const source = { 'safe-opaque': Buffer.from(FILE_IDENTITY, 'utf8').toString('hex') }
  const cell = { locale: 'en', surfaceClass: 'nav' }
  const memberToken = sha(
    evidencePreimage('logical-input-path-member', 'configuration-file', { type: 'string' })
  )
  const occurrence = {
    finding: findingKey(
      compatible,
      'project-profile-input-not-json-compatible',
      'non-portable-number'
    ),
    primary: {
      kind: 'entry-source',
      origin: 'configuration-file',
      source,
      path: [{ 'redacted-member': { token: memberToken } }],
      span: { start: '23', end: '28' }
    },
    ordinal: '0',
    related: []
  }
  const decision = {
    cell,
    source: 'default',
    evidence: {
      kind: 'configuration-value',
      origin: 'configuration-file',
      source,
      value: { 'exact-json-pointer': '/profiles/web/coverage/defaultMode' },
      span: { start: '2466', end: '2483' }
    }
  }
  return [
    ['entry-finding', unique, finding(unique, 'project-profile-json-member-duplicate')],
    ['entry-evaluation-status', nodes, { unit: nodes, state: 'evaluated' }],
    ['finding-occurrence', compatible, occurrence],
    ['coverage-decision-evidence', table, decision],
    [
      'evidence-index',
      surface,
      { kind: 'artifact-input', origin: 'intent-surface-class-vocabulary', component: [] }
    ],
    ['entry-dependency', dependencies, { slot: 'profile-selector', selector: { absent: null } }],
    [
      'shared-unavailability-cause',
      unique,
      { cause: findingKey(unique, 'project-profile-json-member-duplicate') }
    ],
    ['shared-finding', target, finding(target, 'project-profile-target-locale-direction-missing')],
    ['shared-evaluation-status', member, { unit: member, state: 'evaluated' }],
    [
      'coverage-decision-basis',
      table,
      { cell, mode: 'direct-required', decision: 'default', domains: [] }
    ],
    ['semantic-dependency', specification, { group: 'profileSpecification', inputs: [] }],
    ['materialized-dependency', materialized, { slot: 'profile-selector' }]
  ]
}

/**
 * Compute every family of the vectors.
 *
 * @param checks - The Check Registry's rows.
 * @param findings - The Finding
 * Registry's rows by code.
 * @param fail - Records one failure.
 * @returns The families.
 */
function compute(checks, findings, fail) {
  const sourceRevisions = []
  for (const domain of [FILE_DOMAIN, CALL_SITE_DOMAIN]) {
    for (const raw of ['', '{}', '設定\n'].map(text => Buffer.from(text, 'utf8'))) {
      const preimage = Buffer.concat([Buffer.from(domain, 'ascii'), frame(1, raw)])
      sourceRevisions.push({
        domain,
        bytes: raw.toString('hex'),
        preimage: preimage.toString('hex'),
        revision: sha(preimage)
      })
    }
  }
  const subjectTokens = SUBJECTS.map(([name, phase, kind, projected]) => {
    const preimage = subjectPreimage(checks, phase, kind, projected)
    const token = sha(preimage)
    if (name in PINNED && token !== `sha256:${PINNED[name]}`) {
      fail(`subject token ${name}: not the digest the crate pinned before`)
    }
    return { name, preimage: preimage.toString('hex'), token }
  })
  const evidenceTokens = EVIDENCE.map(([evidenceKind, origin, projected]) => {
    const preimage = evidencePreimage(evidenceKind, origin, projected)
    return {
      evidenceKind,
      origin,
      projected,
      preimage: preimage.toString('hex'),
      token: sha(preimage)
    }
  })
  const views = accountingViews(checks, findings).map(([recordKind, owner, view]) => {
    const accounting = { owner, record: { [recordKind]: view } }
    const preimage = encode(accounting)
    return { recordKind, accounting, preimage: preimage.toString('hex'), digest: sha(preimage) }
  })
  return { sourceRevisions, subjectTokens, evidenceTokens, accountingViews: views }
}

const vectors = JSON.parse(readFileSync(vectorsPath, 'utf8'))
const checks = JSON.parse(readFileSync(checksPath, 'utf8')).rows
const findings = new Map(
  JSON.parse(readFileSync(findingsPath, 'utf8')).rows.map(row => [row.code, row])
)
let failures = 0
const fail = message => {
  console.error(message)
  failures += 1
}
if (!isDeepStrictEqual(Object.keys(vectors), ['note', ...FAMILIES])) {
  fail(`the vectors hold ${Object.keys(vectors).join(', ')}, not the note and the four families`)
}
const computed = compute(checks, findings, fail)
for (const family of FAMILIES) {
  const committed = vectors[family] ?? []
  const own = computed[family]
  if (committed.length !== own.length) {
    fail(`${family}: ${committed.length} vectors, not the ${own.length} computed`)
  }
  for (const [index, vector] of own.entries()) {
    if (!isDeepStrictEqual(committed[index], vector)) {
      fail(
        `${family}[${index}]: not what this implementation computes, ${JSON.stringify(vector).slice(0, 120)}`
      )
    }
  }
}

if (failures > 0) {
  console.error(`\n${failures} Evidence record vector check(s) failed`)
  process.exit(1)
}
console.log(
  `${FAMILIES.map(family => `${computed[family].length} ${family}`).join(', ')} agree with an independent implementation`
)
