import { afterEach, beforeEach, describe, expect, test, vi } from 'vite-plus/test'

import { delayed, paced } from '../src/pace.ts'

describe('paced', () => {
  /** When each piece of work was done, from the start of the test. */
  let done: number[] = []

  /**
   * What has work done that takes a time of its own.
   *
   * @param takes - How long it takes, in milliseconds.
   * @returns The function that has it done.
   */
  function working(takes: number): () => void {
    return paced(() => {
      done.push(performance.now())
      vi.advanceTimersByTime(takes)
    })
  }

  beforeEach(() => {
    done = []
    vi.useFakeTimers({ now: 0 })
  })

  afterEach(() => {
    vi.useRealTimers()
  })

  test('work that takes little is done at each call', () => {
    const work = working(0.1)
    for (let index = 0; index < 1000; index++) {
      work()
      vi.advanceTimersByTime(1)
    }
    expect(done).toHaveLength(1000)
  })

  test('many calls at once are answered at once, until they took ten milliseconds', () => {
    const work = working(2)
    for (let index = 0; index < 100; index++) {
      work()
    }
    expect(done).toEqual([0, 2, 4, 6, 8, 10])
    // The others are answered together, once a tenth of the time is left for them.
    vi.advanceTimersByTime(1000)
    expect(done).toEqual([0, 2, 4, 6, 8, 10, 32])
  })

  test('work that takes long is done again once it has rested nine times as long', () => {
    const work = working(50)
    work()
    // At 50 ms, 40 more than what goes unnoticed.
    work()
    vi.advanceTimersByTime(399)
    expect(done).toEqual([0])
    vi.advanceTimersByTime(1)
    expect(done).toEqual([0, 450])
  })

  test('work that is asked for after a rest waits for another', () => {
    const work = working(50)
    work()
    work()
    vi.advanceTimersByTime(400)
    work()
    vi.advanceTimersByTime(500)
    expect(done).toEqual([0, 450, 1000])
  })

  test('a page that was left alone for long has no more work done at once', () => {
    const work = working(2)
    vi.advanceTimersByTime(60_000)
    for (let index = 0; index < 100; index++) {
      work()
    }
    expect(done).toHaveLength(6)
  })

  test('work that is asked for all the time takes a tenth of it', () => {
    for (const takes of [1, 4, 16, 64]) {
      const start = performance.now()
      done = []
      const work = working(takes)
      while (performance.now() < start + 60_000) {
        work()
        vi.advanceTimersByTime(1)
      }
      const share = (done.length * takes) / (performance.now() - start)
      expect(share, `${takes} ms`).toBeGreaterThan(0.08)
      expect(share, `${takes} ms`).toBeLessThan(0.105)
    }
  })

  test('a call that comes once it has rested is answered, though no timer is', () => {
    // As in a page that is not shown, where a timer waits for a second or more.
    vi.stubGlobal('setTimeout', () => 0)
    try {
      const work = working(50)
      work()
      work()
      vi.advanceTimersByTime(300)
      work()
      expect(done).toEqual([0])
      vi.advanceTimersByTime(200)
      work()
      expect(done).toEqual([0, 550])
    } finally {
      vi.unstubAllGlobals()
    }
  })

  test.each([
    { what: 'that reads a great many texts', takes: 5000 },
    { what: 'a debugger stops', takes: 3_600_000 }
  ])('work $what rests for no more than a second', ({ takes }) => {
    const work = working(takes)
    work()
    work()
    vi.advanceTimersByTime(999)
    expect(done).toEqual([0])
    vi.advanceTimersByTime(1)
    expect(done).toEqual([0, takes + 1000])
  })

  test('work goes on on a page whose test has time stand still', async () => {
    vi.useRealTimers()
    const now = performance.now.bind(performance)
    const work = paced(() => {
      const start = now()
      done.push(start)
      while (now() < start + 15) {
        // As long as it takes to be noticed.
      }
    })
    vi.useFakeTimers()
    work()
    work()
    expect(done).toHaveLength(1)
    vi.useRealTimers()
    await vi.waitFor(() => {
      expect(done).toHaveLength(2)
    })
  })
})

describe('delayed', () => {
  /** When each piece of work was done, from the start of the test. */
  let done: number[] = []

  /** What has work done that takes no time. */
  let later: (after: number) => void

  beforeEach(() => {
    done = []
    vi.useFakeTimers({ now: 0 })
    later = delayed(() => {
      done.push(performance.now())
    })
  })

  afterEach(() => {
    vi.useRealTimers()
  })

  test('work is done once, after the time it is given', () => {
    later(30)
    vi.advanceTimersByTime(29)
    expect(done).toEqual([])
    vi.advanceTimersByTime(1000)
    expect(done).toEqual([30])
  })

  test('a call while the work waits puts it neither off nor earlier', () => {
    later(30)
    vi.advanceTimersByTime(20)
    later(30)
    later(1)
    vi.advanceTimersByTime(1000)
    expect(done).toEqual([30])
  })

  test('a call after it was done has it done again', () => {
    later(30)
    vi.advanceTimersByTime(30)
    later(5)
    vi.advanceTimersByTime(1000)
    expect(done).toEqual([30, 35])
  })

  test('the work may ask for itself again', () => {
    const again = delayed(() => {
      done.push(performance.now())
      if (done.length < 3) {
        again(10)
      }
    })
    again(10)
    vi.advanceTimersByTime(1000)
    expect(done).toEqual([10, 20, 30])
  })
})
