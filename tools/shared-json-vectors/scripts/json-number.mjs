/**
 * JSON numbers kept as the text JSON wrote, which `JSON.parse` alone turns
 * into binary floating point, and read as exact decimals.
 */

/**
 * A JSON number as the text JSON wrote it.
 */
export class JsonNumber {
  /**
   * Keep a number's text.
   *
   * @param source - The number's text.
   */
  constructor(source) {
    this.source = source
  }

  /**
   * The number as its sign, its significant digits, and the exponent of the
   * last of them.
   *
   * @returns What {@link readNumber} reads from the text.
   */
  get number() {
    return readNumber(this.source)
  }
}

/**
 * Parse JSON text, keeping each number's text.
 *
 * @param text - The JSON text.
 * @returns The value, with each number a `JsonNumber`.
 */
export function parseJson(text) {
  return JSON.parse(text, (_name, value, context) => {
    if (typeof value !== 'number') {
      return value
    }
    if (context?.source === undefined) {
      throw new Error('JSON.parse does not give the source text of numbers')
    }
    return new JsonNumber(context.source)
  })
}

/**
 * Read a number's text as its sign, its significant digits, and the exponent
 * of the last of them.
 *
 * @param text - The number's text.
 * @returns The sign (-1, 0, or 1), the digits, and the exponent, or null when
 *   the text is not a JSON number.
 */
export function readNumber(text) {
  const match = /^(-?)(0|[1-9]\d*)(?:\.(\d+))?(?:e([+-]?\d+))?$/i.exec(text)
  if (match === null) {
    return null
  }
  const [, minus, whole, fraction = '', written = '0'] = match
  const significant = (whole + fraction).replace(/^0+/, '')
  if (significant === '') {
    return { sign: 0, digits: '', exponent: 0n }
  }
  const digits = significant.replace(/0+$/, '')
  return {
    sign: minus === '-' ? -1 : 1,
    digits,
    exponent: BigInt(written) - BigInt(fraction.length) + BigInt(significant.length - digits.length)
  }
}
