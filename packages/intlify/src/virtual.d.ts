/**
 * @license MIT
 * @author kazuya kawaguchi (a.k.a. kazupon)
 */

/**
 * The modules the Intlify build integration generates.
 */
declare module 'virtual:intlify/locales' {
  /**
   * The generated module of one locale.
   */
  export interface LocaleModule {
    /** The locale it formats in. */
    readonly locale: string
    /** Each message's canonical parameter names, in handle order. */
    readonly parameters: readonly (readonly string[])[]
    /** The kind of each of those parameters, `text` or `number`. */
    readonly kinds: readonly (readonly ('text' | 'number')[])[]
    /** Each message's formatting function, in handle order. */
    readonly messages: readonly ((slots: readonly (string | number)[]) => string)[]
  }

  /** Each requested locale's module, by locale. */
  export const locales: Readonly<Record<string, () => Promise<LocaleModule>>>
}
