import { describe, expect, test } from 'vite-plus/test'

import * as authoring from '../src/index.ts'

describe('the root entry', () => {
  test('exports the three authoring intrinsics and nothing else', () => {
    expect(Object.keys(authoring).toSorted((a, b) => a.localeCompare(b))).toEqual([
      'intent',
      'mf2',
      'noIntent'
    ])
  })

  test('an intrinsic that was not replaced throws', () => {
    expect(() => authoring.intent('Save')).toThrow('intent() ran without being replaced')
    expect(() => authoring.mf2`Hello {$name}!`).toThrow('mf2() ran without being replaced')
    expect(() => authoring.noIntent('Intlify', 'Product name')).toThrow(
      'noIntent() ran without being replaced'
    )
  })
})
