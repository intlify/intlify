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
    /** The kind of each of those parameters. */
    readonly kinds: readonly (readonly ('text' | 'number' | 'text-or-number' | 'amount')[])[]
    /**
     * Each message's formatting function, in handle order: it takes the
     * call's values in slot order, an amount as its number and currency
     * code, and a context it records value failures through.
     */
    readonly messages: readonly ((
      slots: readonly (
        | string
        | number
        | { readonly value: number; readonly currency: string }
        | null
        | undefined
      )[],
      context: {
        readonly fail: (
          type:
            | 'unresolved-variable'
            | 'bad-operand'
            | 'bad-option'
            | 'bad-selector'
            | 'unsupported-operation',
          slot: number
        ) => void
      }
    ) => string)[]
  }

  /**
   * What a Localizer does with a value failure unless the application says:
   * `'throw'` in a development build, `'report'` in a production build.
   */
  export const errors: 'throw' | 'report'

  /** Each requested locale's module, by locale. */
  export const locales: Readonly<Record<string, () => Promise<LocaleModule>>>
}
