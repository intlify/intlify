/**
 * @license MIT
 * @author kazuya kawaguchi (a.k.a. kazupon)
 */

/**
 * How the integration gives the warnings of a project: all of them, those a
 * production build stops at, and, on the dev server, those a reader was not
 * told of yet.
 *
 * @module
 */

import type { WarningKind } from './native.ts'

/**
 * What a reader was told of: how many places each kind of warning was
 * reported at for each subject.
 */
export type Told = ReadonlyMap<string, number>

/**
 * How many places the warnings are reported at.
 *
 * @param kinds - The warnings.
 * @returns The number of places.
 */
export function countOf(kinds: readonly WarningKind[]): number {
  return kinds.reduce((count, { places }) => count + places.length, 0)
}

/**
 * The warnings of several lists as one, each kind once, with the places of
 * every list.
 *
 * @param lists - The lists.
 * @returns The kinds, in the order of the lists.
 */
export function merged(...lists: readonly (readonly WarningKind[])[]): WarningKind[] {
  const kinds = new Map<string, WarningKind>()
  for (const { said, places } of lists.flat()) {
    kinds.set(said, { said, places: [...(kinds.get(said)?.places ?? []), ...places] })
  }
  return [...kinds.values()]
}

/**
 * Say what the warnings are, for one log entry: how many there are, then
 * each kind, with what it means, how to fix it and each place it is at,
 * every line indented under the first.
 *
 * @param kinds - The warnings.
 * @returns The text, without a prefix.
 */
export function warned(kinds: readonly WarningKind[]): string {
  return `${countOf(kinds)} warning(s):${listed(kinds)}`
}

/**
 * What a production build that stops at warnings says. It names each, as a
 * reader may see nothing else the build said.
 *
 * @param kinds - The warnings that stop it.
 * @returns The text.
 */
export function stopped(kinds: readonly WarningKind[]): string {
  return `${countOf(kinds)} warning(s) stop a production build: fix each where it is, or pass \`stopOnWarnings: false\` to intlify() to build anyway${listed(kinds)}`
}

/**
 * What a reader is told once of `kinds`: each place whose subject is
 * reported more often than the reader was told, with every place of that
 * subject, as a place that only moved is no news.
 *
 * @param kinds - The warnings now.
 * @param told - What the reader was told of before.
 * @returns The warnings to tell of, and what the reader is told of then.
 */
export function newIn(
  kinds: readonly WarningKind[],
  told: Told
): { readonly fresh: WarningKind[]; readonly now: Told } {
  const now = new Map<string, number>()
  const key = (said: string, subject: string) => `${said}\n${subject}`
  for (const { said, places } of kinds) {
    for (const { subject } of places) {
      now.set(key(said, subject), (now.get(key(said, subject)) ?? 0) + 1)
    }
  }
  const isNew = (subject: string) => (now.get(subject) ?? 0) > (told.get(subject) ?? 0)
  const fresh = kinds
    .map(({ said, places }) => ({
      said,
      places: places.filter(({ subject }) => isNew(key(said, subject)))
    }))
    .filter(({ places }) => places.length > 0)
  return { fresh, now }
}

/**
 * Each kind on lines of its own, then its places, indented under a line
 * before them.
 *
 * @param kinds - The warnings.
 * @returns The lines, each after a line break.
 */
function listed(kinds: readonly WarningKind[]): string {
  return kinds
    .flatMap(({ said, places }) => [
      ...said.split('\n'),
      ...places.map(({ shown }) => `  ${shown}`)
    ])
    .map(line => `\n  ${line}`)
    .join('')
}
