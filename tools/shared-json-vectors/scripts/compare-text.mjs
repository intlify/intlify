/**
 * Compare two strings by their unsigned UTF-8 bytes, the order the shared
 * JSON representation sorts names and paths in.
 *
 * @param left - The first string.
 * @param right - The second string.
 * @returns Negative, zero, or positive, as for a sort.
 */
export function compareText(left, right) {
  return Buffer.compare(Buffer.from(left, 'utf8'), Buffer.from(right, 'utf8'))
}
