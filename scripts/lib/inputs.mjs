/**
 * Read the first given value among arguments and environment variables.
 *
 * @param values - Candidate values, in order of preference.
 * @returns The first value that is neither nullish nor empty, or `undefined`.
 */
export function firstNonEmpty(...values) {
  return values.find(value => value != null && value !== '')
}

/**
 * Read a positive integer from an environment variable.
 *
 * @param name - The variable's name.
 * @param fallback - The value when the variable is unset or empty.
 * @returns The integer.
 * @throws {Error} When the variable holds anything but a positive integer.
 */
export function readPositiveIntegerEnv(name, fallback) {
  const rawValue = process.env[name]
  if (rawValue == null || rawValue === '') {
    return fallback
  }

  const value = Number(rawValue)
  if (!Number.isInteger(value) || value <= 0) {
    throw new Error(`${name} must be a positive integer`)
  }
  return value
}
