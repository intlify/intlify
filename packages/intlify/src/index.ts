/**
 * @license MIT
 * @author kazuya kawaguchi (a.k.a. kazupon)
 */

/**
 * The authoring intrinsics.
 *
 * Application source imports these to say which text is localized and how. A
 * build integration recognizes each call, replaces it with the localized
 * message, and removes the import, so nothing exported here runs in a built
 * application. A call that reaches run time was not replaced, and throws.
 *
 * @module
 */

/**
 * A message declared with {@link mf2}, which {@link intent} formats where the
 * text is used.
 */
export interface MessageDeclaration {
  /** Keeps a declaration from being written as an object literal. */
  readonly __intlifyMessageDeclaration: never
}

/**
 * An amount of money: a finite number and its currency, a code of three
 * letters such as `USD`.
 */
export type Amount = {
  /** The number. */
  readonly value: number
  /** The currency, as a code of three letters. */
  readonly currency: string
}

/**
 * A date, a time, or both: a `Date`, an instant; a string as MessageFormat
 * 2 writes a date/time literal, such as `2026-12-14`,
 * `2026-12-14T09:30:00`, or `2026-12-14T09:30:00+09:00`, a floating date
 * or date and time without an offset and an instant with one; or a value
 * of the engine's own Temporal: an `Instant`, a `ZonedDateTime`, a
 * `PlainDateTime`, a `PlainDate`, or a `PlainTime`. The Temporal types are
 * written by the tag each carries, so these declarations need no Temporal
 * of their own. A value of a Temporal library is refused when it is
 * formatted. Give an `Instant` as a `Date`, such as
 * `new Date(instant.epochMilliseconds)`, and a `ZonedDateTime` too where
 * its instant must be exact, with its time zone as a `timeZone` option if
 * the message needs it. Give a `PlainDateTime`, a `PlainDate`, or a
 * `ZonedDateTime` whose offset is whole minutes, of the years 1 to 9999,
 * as the string that `toString` writes with `{ calendarName: 'never',
 * smallestUnit: 'millisecond', timeZoneName: 'never' }`, which is such a
 * literal; `toString` rounds an offset of seconds to minutes, which moves
 * the instant. A `PlainTime` has no such string. A number is not one.
 */
export type DateTime =
  | Date
  | string
  | {
      readonly [Symbol.toStringTag]:
        | 'Temporal.Instant'
        | 'Temporal.ZonedDateTime'
        | 'Temporal.PlainDateTime'
        | 'Temporal.PlainDate'
        | 'Temporal.PlainTime'
    }

/**
 * The values a message's parameters take, as its source message fixes by
 * the function it applies to each: a string for `:string`; a finite number
 * for `:number`, `:integer`, `:percent`, `:offset`, and `:currency` with a
 * currency; an {@link Amount} for `:currency` without one; a
 * {@link DateTime} for `:date`, `:time`, and `:datetime`; and a string or a
 * finite number for a parameter it leaves unannotated.
 */
export type MessageParameters = Readonly<Record<string, string | number | Amount | DateTime>>

/**
 * Localize UI text where it is used.
 *
 * @param source - The message, as source-locale text in MessageFormat 2 syntax or as a declaration made with {@link mf2}.
 * @param parameters - The value of each placeholder the message names.
 * @returns The localized text, once a build integration has replaced the call.
 */
export function intent(
  source: string | MessageDeclaration,
  parameters?: MessageParameters
): string {
  return notReplaced('intent', [source, parameters])
}

/**
 * Declare a message once, in MessageFormat 2 syntax, to use it from several
 * places with {@link intent}.
 *
 * @param strings - The message text. It takes no substitutions.
 * @param substitutions - None; the tag accepts only literal text.
 * @returns The declaration, once a build integration has replaced the tag.
 */
export function mf2(
  strings: TemplateStringsArray,
  ...substitutions: readonly never[]
): MessageDeclaration {
  return notReplaced('mf2', [strings, substitutions])
}

/**
 * Mark text that is not localized, with the reason why.
 *
 * @typeParam T - The type wanted where the text is written, such as a union
 * of names; `string` where nothing says.
 * @param value - The text, used as it is.
 * @param reason - Why the text is not localized, such as a product name.
 * @returns The text, once a build integration has replaced the call.
 */
export function noIntent<T extends string = string>(value: NoInfer<T>, reason: string): T {
  return notReplaced('noIntent', [value, reason])
}

function notReplaced(name: string, _args: readonly unknown[]): never {
  throw new Error(
    `intlify: ${name}() ran without being replaced. Build the application with an Intlify build integration.`
  )
}
