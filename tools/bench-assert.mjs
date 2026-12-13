/**
 * Shape assertions the benchmark result validators share. Each names the
 * JSON pointer of the value it refuses.
 */

/**
 * Fail unless a value is a JSON object.
 *
 * @param value - The value.
 * @param pointer - Where it is in the result.
 */
export function assertObject(value, pointer) {
  if (value === null || typeof value !== 'object' || Array.isArray(value)) {
    throw new Error(`${pointer} must be an object`)
  }
}

/**
 * Fail unless a value is an array.
 *
 * @param value - The value.
 * @param pointer - Where it is in the result.
 */
export function assertArray(value, pointer) {
  if (!Array.isArray(value)) {
    throw new Error(`${pointer} must be an array`)
  }
}

/**
 * Fail unless a value is a non-empty string.
 *
 * @param value - The value.
 * @param pointer - Where it is in the result.
 */
export function assertString(value, pointer) {
  if (typeof value !== 'string' || value.length === 0) {
    throw new Error(`${pointer} must be a non-empty string`)
  }
}
