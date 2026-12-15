/**
 * @license MIT
 * @author kazuya kawaguchi (a.k.a. kazupon)
 */

/**
 * The authoring intrinsic that assembles a message into DOM nodes.
 *
 * A message's markup, such as `{#link}documentation{/link}`, marks where its
 * text needs an element, and each translation moves it with its language's
 * word order. {@link intentNodes} gives each markup name the function that
 * creates its element. A build integration recognizes each call, replaces
 * it with the localized nodes, and removes the import, as it does for the
 * intrinsics of `intlify`, so nothing exported here runs in a built
 * application. A call that reaches run time was not replaced, and throws.
 *
 * @module
 */

import type { MessageDeclaration, MessageParameters } from './index.ts'

/**
 * The options of one markup, as the localized message resolves them: each a
 * string, or a number a parameter gives. An option whose value fails is
 * left out, and `u:id` is never among them.
 */
export type MarkupOptions = Readonly<Record<string, string | number>>

/**
 * The function that creates the element of each markup name a message
 * uses. It is called once for each open or standalone markup of that name,
 * with the markup's options, and returns a new element; the text between
 * an open markup and its close markup is appended after the children the
 * function gave the element.
 */
export type MarkupElements = Readonly<Record<string, (options: MarkupOptions) => Element>>

/**
 * Localize UI text with markup where it is used, assembled into DOM nodes.
 *
 * The text and values become Text nodes, which parse nothing, so neither a
 * translation nor a value can add an element or an attribute.
 *
 * @param source - The message, as source-locale text in MessageFormat 2 syntax or as a declaration made with `mf2`.
 * @param elements - The function that creates the element of each markup name the message uses.
 * @param parameters - The value of each placeholder the message names.
 * @returns The localized nodes, once a build integration has replaced the call.
 */
export function intentNodes(
  source: string | MessageDeclaration,
  elements: MarkupElements,
  parameters?: MessageParameters
): DocumentFragment {
  return notReplaced('intentNodes', [source, elements, parameters])
}

function notReplaced(name: string, _args: readonly unknown[]): never {
  throw new Error(
    `intlify: ${name}() ran without being replaced. Build the application with an Intlify build integration.`
  )
}
