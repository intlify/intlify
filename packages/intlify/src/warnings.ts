/**
 * @license MIT
 * @author kazuya kawaguchi (a.k.a. kazupon)
 */

/**
 * Which warnings the integration gives on a dev server: those a reader was
 * not told of yet.
 *
 * @module
 */

import type { WarnedPlace, WarningKind } from './native.ts'

/**
 * The warnings of a project.
 */
export interface Warnings {
  /** Those of its sources, its configuration, and its page. */
  readonly project: readonly WarningKind[]
  /** Those only the build tool finds. */
  readonly outside: readonly WarningKind[]
}

/**
 * What a reader was told of one subject of a kind of warning.
 */
export interface Counted {
  /** How many places the kind was reported at for the subject. */
  readonly places: number
  /** How many of those a text left out, though no command lists them. */
  readonly unsaid: number
}

/**
 * What a reader was told of: each subject of each kind of warning.
 */
export type Told = ReadonlyMap<string, Counted>

/**
 * What there is to tell a reader of now.
 */
export interface News {
  /** The warnings to tell of. */
  readonly fresh: Warnings
  /** How many of their places the reader was not told of before. */
  readonly places: number
  /** What the reader is told of once a text says them all. */
  readonly now: Told
}

/**
 * What a reader is told of now: each place whose subject is reported more
 * often than the reader was told, with every place of that subject, as a place
 * that only moved is no news; and each that was left out before. Those are the
 * last of their subject in its file, as a text says the first.
 *
 * @param warnings - The warnings now.
 * @param told - What the reader was told of before.
 * @returns What there is to tell of.
 */
export function newIn(warnings: Warnings, told: Told): News {
  const fresh = new Set<WarnedPlace>()
  const now = new Map<string, Counted>()
  let places = 0
  for (const [key, all] of placesOf([...warnings.project, ...warnings.outside])) {
    const before = told.get(key) ?? { places: 0, unsaid: 0 }
    const isMore = all.length > before.places
    const tell = isMore ? all : all.slice(Math.max(all.length - before.unsaid, 0))
    for (const place of tell) {
      fresh.add(place)
    }
    // Which of them the reader was told of cannot be known, only how many.
    places += tell.length - (isMore ? before.places - before.unsaid : 0)
    now.set(key, { places: all.length, unsaid: 0 })
  }
  const freshOf = (kinds: readonly WarningKind[]) => only(kinds, place => fresh.has(place))
  return {
    fresh: { project: freshOf(warnings.project), outside: freshOf(warnings.outside) },
    places,
    now
  }
}

/**
 * All there is in the files that some warnings are in.
 *
 * @param some - The warnings.
 * @param all - Those among which they are.
 * @returns Those of `all` in the same files.
 */
export function beside(
  some: readonly WarningKind[],
  all: readonly WarningKind[]
): readonly WarningKind[] {
  const paths = new Set(some.flatMap(kind => kind.places.map(({ path }) => path)))
  return only(all, ({ path }) => paths.has(path))
}

/**
 * What a reader is told of by a text that leaves some of it out.
 *
 * @param told - What the reader is told of once a text says all of it.
 * @param unsaid - The warnings the text leaves out.
 * @returns What the reader is told of.
 */
export function without(told: Told, unsaid: readonly WarningKind[]): Told {
  const left = [...placesOf(unsaid)].map(([key, { length }]): [string, Counted] => [
    key,
    { places: told.get(key)?.places ?? length, unsaid: length }
  ])
  return new Map([...told, ...left])
}

/**
 * Those of some kinds of warnings that are at certain places.
 *
 * @param kinds - The kinds.
 * @param is - Whether a place is one of those.
 * @returns Each kind with those of its places, but one that is at none.
 */
function only(
  kinds: readonly WarningKind[],
  is: (place: WarnedPlace) => boolean
): readonly WarningKind[] {
  return kinds
    .map(kind => ({ ...kind, places: kind.places.filter(is) }))
    .filter(({ places }) => places.length > 0)
}

/**
 * The places each of some kinds is reported at for each subject, which are in
 * one file, in their order there, as a text says them.
 *
 * @param kinds - The kinds.
 * @returns The places, by kind and subject.
 */
function placesOf(kinds: readonly WarningKind[]): Map<string, WarnedPlace[]> {
  const places = new Map<string, WarnedPlace[]>()
  for (const kind of kinds) {
    for (const place of kind.places) {
      const key = keyOf(kind, place.subject)
      const others = places.get(key)
      if (others === undefined) {
        places.set(key, [place])
      } else {
        others.push(place)
      }
    }
  }
  for (const those of places.values()) {
    those.sort((one, other) => one.line - other.line || one.column - other.column)
  }
  return places
}

/**
 * What a subject of a kind of warning is known by. The same code with another
 * meaning is another kind.
 *
 * @param kind - The kind.
 * @param subject - The subject of one of its places.
 * @returns The key.
 */
function keyOf({ reason, meaning, fix }: WarningKind, subject: string): string {
  return [reason, meaning, fix, subject].join('\n')
}
