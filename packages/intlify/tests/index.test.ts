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

// What these check is that they compile; each call throws where it runs.
describe('the type of what noIntent() gives', () => {
  type Size = 'small' | 'large'
  const replaced = 'noIntent() ran without being replaced'

  test('the text is of the type wanted where it is written', () => {
    class Card {
      size: Size = authoring.noIntent('small', 'A size')
    }
    const grown = (size: Size = authoring.noIntent('small', 'A size')): Size => size
    const other = (size: Size): Size =>
      size === 'small' ? authoring.noIntent('large', 'A size') : size
    expect(() => new Card()).toThrow(replaced)
    expect(() => grown()).toThrow(replaced)
    expect(() => other('small')).toThrow(replaced)
    // @ts-expect-error -- no size is named so.
    expect(() => grown(authoring.noIntent('medium', 'A size'))).toThrow(replaced)
  })

  test('the text is any string where nothing says what is wanted', () => {
    const renamed = () => {
      let brand = authoring.noIntent('Acme', 'A brand')
      brand = 'Another'
      return brand
    }
    const known = (role: string) =>
      [authoring.noIntent('admin', 'A role'), authoring.noIntent('owner', 'A role')].includes(role)
    expect(renamed).toThrow(replaced)
    expect(() => known('guest')).toThrow(replaced)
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
