/**
 * The suite checker's own readings of the Resolver Cases' Shared results,
 * which take everything they read as arguments.
 *
 * Two expected outcomes from one Materialized Resolution Input Set agree on
 * their Shared projection and their Shared terminal states, whatever bytes
 * spelled the set: the file and programmatic entries of a case that spell
 * one value under one selector. A twin, which spells its original's
 * configuration in other bytes or lists its sets and its collection in
 * another order, agrees with its original on its outcome, Shared projection,
 * and Shared terminal states on each side both pair, which no relation
 * compares. The one entry of a file-only or
 * programmatic-only case that fails at entry admission reaches no value and
 * so has no Shared evidence, and no expected outcome holds a secret an
 * entry submits without marking it non-secret.
 */

import { createHash } from 'node:crypto'
import { isDeepStrictEqual } from 'node:util'

/** The two entry sides of a Resolver Case. */
export const SIDES = ['file', 'programmatic']

/**
 * Each twin of the suite, which spells its original's configuration in other
 * bytes or lists its sets and its collection in another order, and so
 * reaches its original's Shared result, by its ID, with its original's.
 */
export const TWINS = new Map([
  ['015-locale-default-not-in-project-reformatted', '015-locale-default-not-in-project'],
  ['015-independent-failures-permuted', '015-independent-failures'],
  ['015-resource-violations-across-groups-reordered', '015-resource-violations-across-groups']
])

/**
 * The Shared terminal states of an expected outcome.
 *
 * @param outcome - The expected outcome.
 * @returns The terminal states of the Shared domain.
 */
export function sharedTerminalStates(outcome) {
  return (outcome?.resolutionEvidence?.terminalStates ?? []).filter(
    state => state?.domain === 'shared'
  )
}

/**
 * Whether two expected outcomes agree on their Shared projection and their
 * Shared terminal states.
 *
 * @param left - One expected outcome.
 * @param right - The other.
 * @returns Whether they do.
 */
export const sameSharedResult = (left, right) =>
  isDeepStrictEqual(left?.resolutionEvidence?.shared, right?.resolutionEvidence?.shared) &&
  isDeepStrictEqual(sharedTerminalStates(left), sharedTerminalStates(right))

/**
 * What is wrong with a twin beside its original, each as listed with its
 * path and its expected outcomes by side: no side both pair, or a side both
 * pair whose outcome or Shared result differs.
 *
 * @param id - The twin's ID.
 * @param original - Its original's ID.
 * @param own - The twin as listed, or undefined.
 * @param other - The original as listed, or undefined.
 * @returns The problems, none when the twin agrees with its original.
 */
export function twinProblems(id, original, own, other) {
  const sides = SIDES.filter(
    side => own?.outcomes[side] !== undefined && other?.outcomes[side] !== undefined
  )
  if (sides.length === 0) {
    return [
      `index: the twin ${id} and its original ${original} are not listed with a side both pair`
    ]
  }
  return sides
    .filter(side => {
      const twin = own.outcomes[side]
      const base = other.outcomes[side]
      return twin.outcome !== base.outcome || !sameSharedResult(twin, base)
    })
    .map(
      side =>
        `${own.path}: its ${side} entry does not expect the outcome, Shared projection, and Shared terminal state of ${original}`
    )
}

/**
 * The closed reasons an entry is left unpaired for because the one entry its
 * case runs fails at entry admission and so reaches no value: raw JSON
 * syntax, a repeated member, bytes that are no UTF-8, and a Snapshot that
 * holds a marker. An entry left alone for another reason, as beside the
 * call-site sidecar only a programmatic entry carries, may reach its value.
 */
export const ENTRY_FAILURES = new Set([
  'raw-json-syntax',
  'duplicate-object-member',
  'malformed-encoding',
  'programmatic-entry-snapshot'
])

/**
 * What is wrong with the one entry a file-only or programmatic-only case
 * runs: Shared evidence beside an entry failure, which reaches no value.
 *
 * @param path - The case's path, for messages.
 * @param entries - The manifest's entries by side.
 * @param outcomes - The expected outcomes by side.
 * @returns The problems, none when each lone entry keeps the rule.
 */
export function loneEntryProblems(path, entries, outcomes) {
  return SIDES.flatMap(side => {
    const other = SIDES.find(each => each !== side)
    const reason = entries?.[other]?.unpaired?.reason
    const outcome = outcomes[side]
    if (
      outcome === undefined ||
      !ENTRY_FAILURES.has(reason) ||
      outcome.resolutionEvidence?.shared === null
    ) {
      return []
    }
    return [
      `${path}: a ${side}-only case left unpaired for ${reason} expects Shared evidence for its ${side} entry`
    ]
  })
}

/**
 * The secrets the suite's entries submit without marking them non-secret:
 * two identities, a selector, and the name of a member no schema declares.
 */
export const CANARIES = [
  'intlify-canary-file-4b1d07',
  'intlify-canary-programmatic-9e2a51',
  'intlify-canary-selector-c7f0e3',
  'intlify-canary-member-58e3aa'
]

/**
 * The canaries a text holds, as given, as the lowercase hexadecimal of their
 * UTF-8 bytes, as an opaque value retains a non-secret identity, or as the
 * lowercase hexadecimal SHA-256 of those bytes.
 *
 * @param text - The text, such as an expected outcome's.
 * @param canaries - The canaries.
 * @returns Each canary the text holds, in the canaries' order.
 */
export const heldCanaries = (text, canaries) =>
  canaries.filter(
    canary =>
      text.includes(canary) ||
      text.includes(Buffer.from(canary, 'utf8').toString('hex')) ||
      text.includes(createHash('sha256').update(canary, 'utf8').digest('hex'))
  )

/**
 * What is wrong with an expected outcome that holds a canary: one problem for
 * each canary it holds, as given, as its hexadecimal, or as its SHA-256.
 *
 * @param path - The expected outcome's path, for messages.
 * @param expected - The expected outcome.
 * @param canaries - The canaries, the suite's by default.
 * @returns The problems, none when it holds no canary.
 */
export const canaryProblems = (path, expected, canaries = CANARIES) =>
  heldCanaries(JSON.stringify(expected), canaries).map(
    canary => `${path}: holds the canary ${canary}, its hexadecimal, or its SHA-256`
  )

/**
 * The texts an entry fixture submits: its own JSON, and that of each body it
 * references.
 *
 * @param input - The entry fixture.
 * @param bodies - The value of each body it references, in its order,
 *   undefined for one that is no JSON file.
 * @returns The texts.
 */
export const submittedTexts = (input, bodies) => [
  JSON.stringify(input),
  ...bodies.map(body => JSON.stringify(body ?? null))
]

/**
 * The canaries no text the entry fixtures submit holds, beside which no
 * expected outcome's leaving them out shows that the resolver keeps them out.
 *
 * @param texts - The texts the entry fixtures submit.
 * @param canaries - The canaries, the suite's by default.
 * @returns Each canary no text holds, in the canaries' order.
 */
export const unsubmittedCanaries = (texts, canaries = CANARIES) =>
  canaries.filter(canary => !texts.some(text => text.includes(canary)))
