/**
 * @license MIT
 * @author kazuya kawaguchi (a.k.a. kazupon)
 */

/**
 * How often the check of the running page looks at it, so that a page that
 * changes all the time is about as fast as without the check, and that a
 * text is seen though the page shows it for a few seconds only.
 *
 * @module
 */

/** What part of the page's time the work takes while the page changes all the time. */
const SHARE = 0.1

/** How much work is done without a rest, in milliseconds: too little for a reader to notice. */
const UNNOTICED = 10

/**
 * How long a rest is at most, in milliseconds, however long the work took:
 * that of a page that drew a great many texts, that stopped in a debugger,
 * or whose computer slept.
 */
const REST = 1000

/**
 * What has work done at once while it takes little of the page's time, and
 * otherwise once it has rested for long enough, one time for all the calls
 * until then.
 *
 * @param work - The work, which is given the time it starts at, in milliseconds.
 * @returns A function that has it done.
 */
export function paced(work: (at: number) => void): () => void {
  // As it is when the page starts: a test may put one in its place whose time
  // stands still.
  const now = performance.now.bind(performance)
  // The work no rest was taken for yet, in milliseconds, and since when.
  let owed = 0
  let since = now()
  const run = (): void => {
    const start = now()
    owed = Math.max(0, owed - (start - since) * SHARE)
    since = start
    if (owed <= UNNOTICED) {
      work(start)
      since = now()
      owed = Math.min(owed + since - start, UNNOTICED + REST * SHARE)
    } else {
      later((owed - UNNOTICED) / SHARE)
    }
  }
  const later = delayed(run)
  return run
}

/**
 * What has work done after a while, one time for all the calls until then.
 *
 * @param work - The work.
 * @returns A function that has it done in as many milliseconds as it is given, or in what is left of those a call before it was.
 */
export function delayed(work: () => void): (after: number) => void {
  // As it is when the page starts, as the time is.
  const wait = setTimeout.bind(globalThis)
  let isWaiting = false
  return after => {
    if (!isWaiting) {
      isWaiting = true
      wait(() => {
        isWaiting = false
        work()
      }, after)
    }
  }
}
