import { describe, expect, test } from 'vite-plus/test'

import { countUpTo } from '../src/sorted.ts'

describe('countUpTo', () => {
  test.each([
    { most: 0, count: 0 },
    { most: 1, count: 1 },
    { most: 2, count: 1 },
    { most: 3, count: 2 },
    { most: 5, count: 4 },
    { most: 6, count: 4 },
    { most: 8, count: 5 },
    { most: 9, count: 5 }
  ])('$count of 1, 3, 5, 5, and 8 are no greater than $most', ({ most, count }) => {
    expect(countUpTo([1, 3, 5, 5, 8], most)).toBe(count)
  })

  test('none of none is', () => {
    expect(countUpTo([], 1)).toBe(0)
  })
})
