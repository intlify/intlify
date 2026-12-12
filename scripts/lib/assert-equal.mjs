/**
 * Fail unless two values are the same.
 *
 * @param actual - The value observed.
 * @param expected - The value required.
 * @param label - What the values are, for the message.
 * @throws {Error} When the values differ, naming both as JSON.
 */
export function assertEqual(actual, expected, label) {
  if (actual !== expected) {
    throw new Error(
      `${label} mismatch: expected ${JSON.stringify(expected)}, got ${JSON.stringify(actual)}`
    )
  }
}
