/**
 * @license MIT
 * @author kazuya kawaguchi (a.k.a. kazupon)
 */

/**
 * Lists of numbers, the least first.
 *
 * @module
 */

/**
 * How many of `numbers` are no greater than `most`.
 *
 * @param numbers - The numbers, the least first.
 * @param most - The greatest one that counts.
 * @returns The count, which is the place in the list of the first that is greater.
 */
export function countUpTo(numbers: readonly number[], most: number): number {
  let [low, high] = [0, numbers.length]
  while (low < high) {
    const middle = (low + high) >>> 1
    if (numbers[middle] <= most) {
      low = middle + 1
    } else {
      high = middle
    }
  }
  return low
}
