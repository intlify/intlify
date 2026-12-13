/**
 * Escape a string so a regular expression matches it literally.
 *
 * @param value - The literal text.
 * @returns The text with every regular expression syntax character escaped.
 */
export function escapeRegExp(value) {
  return value.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')
}
