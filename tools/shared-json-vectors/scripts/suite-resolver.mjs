/**
 * The suite checker's own readings of the Resolver Cases' Shared results,
 * which take everything they read as arguments.
 *
 * Two expected outcomes from one Materialized Resolution Input Set agree on
 * their Shared projection and their Shared terminal states, whatever bytes
 * spelled the set: the file and programmatic entries of a case that spell
 * one value under one selector, and a twin, which spells its original's
 * configuration in other bytes, and its original, which also agree on their
 * outcome on each side both pair.
 */

import { isDeepStrictEqual } from 'node:util'

/** The two entry sides of a Resolver Case. */
export const SIDES = ['file', 'programmatic']

/**
 * Each twin of the suite, which spells its original's configuration in other
 * bytes and so reaches its original's Materialized Resolution Input Set, by
 * its ID, with its original's.
 */
export const TWINS = new Map([
  ['015-locale-default-not-in-project-reformatted', '015-locale-default-not-in-project']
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
