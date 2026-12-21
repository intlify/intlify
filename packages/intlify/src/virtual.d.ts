/**
 * @license MIT
 * @author kazuya kawaguchi (a.k.a. kazupon)
 */

/**
 * The modules the Intlify build integration generates.
 */
declare module 'virtual:intlify/locales' {
  /**
   * A call's value as a generated function takes it.
   */
  type Slot =
    | string
    | number
    | { readonly value: number; readonly currency: string }
    | {
        readonly kind: 0 | 1 | 2 | 3
        readonly ms: number
        readonly zone: string | undefined
      }
    | null
    | undefined

  /**
   * What a generated function records value failures through and reads the
   * time zone from.
   */
  type Context = {
    readonly fail: (
      type:
        | 'unresolved-variable'
        | 'bad-operand'
        | 'bad-option'
        | 'bad-selector'
        | 'unsupported-operation',
      slot: number
    ) => void
    readonly timeZone: string
  }

  /**
   * The generated module of one locale.
   */
  export interface LocaleModule {
    /** The locale it formats in. */
    readonly locale: string
    /**
     * The link identity of the production build that generated it; absent
     * in a development build.
     */
    readonly release?: string
    /** Each message's canonical parameter names, in handle order. */
    readonly parameters: readonly (readonly string[])[]
    /** The kind of each of those parameters. */
    readonly kinds: readonly (readonly (
      | 'text'
      | 'number'
      | 'text-or-number'
      | 'amount'
      | 'date-time'
    )[])[]
    /**
     * Each message's text function, in handle order, or `null` for a
     * message no use formats to text: it takes the call's values in slot
     * order, an amount as its number and currency code and a date or a
     * time as its kind, milliseconds, and time zone, and a context it
     * records value failures through and reads the time zone from.
     */
    readonly messages: readonly (((slots: readonly Slot[], context: Context) => string) | null)[]
    /**
     * Each message's parts function, in handle order, or `null` for a
     * message no use assembles into DOM nodes; absent when no use
     * assembles any. It takes what a text function takes, and returns the
     * parts: a string for each text run and each value, and for each
     * markup its form (`0` open, `1` close, `2` standalone), its name, and
     * its options, if any, as each name followed by its value, `undefined`
     * for one whose value failed.
     */
    readonly parts?: readonly (
      | ((
          slots: readonly Slot[],
          context: Context
        ) => readonly (
          | string
          | readonly [0 | 1 | 2, string, (readonly (string | number | undefined)[])?]
        )[])
      | null
    )[]
    /**
     * The markup names of the source of each message a use assembles, or
     * `null`; absent with `parts`.
     */
    readonly markup?: readonly (readonly string[] | null)[]
  }

  /**
   * What a Localizer does with a value failure unless the application says:
   * `'throw'` in a development build, `'report'` in a production build.
   */
  export const errors: 'throw' | 'report'

  /**
   * The link identity every module of a production build carries, or
   * `null` in a development build, whose modules carry none.
   */
  export const release: string | null

  /** Each requested locale's module, by locale. */
  export const locales: Readonly<Record<string, () => Promise<LocaleModule>>>
}
