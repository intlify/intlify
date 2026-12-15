import { describe, expect, test } from 'vite-plus/test'

import * as dom from '../src/dom.ts'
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

describe('the DOM entry', () => {
  test('exports the intrinsic that assembles DOM nodes and nothing else', () => {
    expect(Object.keys(dom)).toEqual(['intentNodes'])
  })

  test('the intrinsic throws when it was not replaced', () => {
    expect(() => dom.intentNodes('{#b}Bold{/b}', { b: () => undefined as never })).toThrow(
      'intentNodes() ran without being replaced'
    )
  })
})
