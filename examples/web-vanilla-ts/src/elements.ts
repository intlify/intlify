/**
 * @license MIT
 * @author kazuya kawaguchi (a.k.a. kazupon)
 */

/**
 * The elements the help sentences' markup becomes: a link to the
 * documentation, and an emphasis. Both sentences share this mapping; the
 * build checks that it names every markup of each, and stops if any file
 * writes one of its properties.
 */
export const elements = {
  /**
   * Create the link to the documentation.
   *
   * @returns The link.
   */
  link: () => {
    const anchor = document.createElement('a')
    anchor.href = '/docs'
    return anchor
  },
  /**
   * Create the emphasis.
   *
   * @returns The emphasis.
   */
  strong: () => document.createElement('strong')
}
