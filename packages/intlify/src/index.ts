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
 * The values a message's parameters take, as its source message fixes by
 * the function it applies to each: a string for `:string`; a finite number
 * for `:number`, `:integer`, `:percent`, `:offset`, and `:currency` with a
 * currency; an {@link Amount} for `:currency` without one; and a string or
 * a finite number for a parameter it leaves unannotated.
 */
export type MessageParameters = Readonly<Record<string, string | number | Amount>>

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
 * @param value - The text, used as it is.
 * @param reason - Why the text is not localized, such as a product name.
 * @returns The text, once a build integration has replaced the call.
 */
export function noIntent(value: string, reason: string): string {
  return notReplaced('noIntent', [value, reason])
}

function notReplaced(name: string, _args: readonly unknown[]): never {
  throw new Error(
    `intlify: ${name}() ran without being replaced. Build the application with an Intlify build integration.`
  )
}
