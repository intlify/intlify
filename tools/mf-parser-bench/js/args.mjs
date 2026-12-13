/**
 * Read `--name value` pairs. A flag without a value reads as `'true'`.
 *
 * @param values - The arguments after the script's path.
 * @returns The options by name.
 * @throws {Error} When an argument is not an option.
 */
export function parseArgs(values) {
  const args = {}
  for (let index = 0; index < values.length; index++) {
    const value = values[index]
    if (!value.startsWith('--')) {
      throw new Error(`Unexpected argument: ${value}`)
    }
    const key = value.slice(2)
    const next = values[index + 1]
    if (!next || next.startsWith('--')) {
      args[key] = 'true'
    } else {
      args[key] = next
      index++
    }
  }
  return args
}

/**
 * Read an option that must be given.
 *
 * @param values - The options by name.
 * @param name - The option's name, without `--`.
 * @returns Its value.
 * @throws {Error} When the option is missing or empty.
 */
export function requiredArg(values, name) {
  const value = values[name]
  if (!value) {
    throw new Error(`Missing required option --${name}`)
  }
  return value
}
