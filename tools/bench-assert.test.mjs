import { describe, expect, test } from 'vite-plus/test'

import { assertArray, assertObject, assertString } from './bench-assert.mjs'

describe('assertObject', () => {
  test('accepts an object', () => {
    expect(() => assertObject({ name: 'parse' }, '/cases/0')).not.toThrow()
  })

  test('refuses null, an array and a scalar, naming the pointer', () => {
    for (const value of [null, [], 'parse', 1]) {
      expect(() => assertObject(value, '/cases/0')).toThrow('/cases/0 must be an object')
    }
  })
})

describe('assertArray', () => {
  test('accepts an array', () => {
    expect(() => assertArray([], '/cases')).not.toThrow()
  })

  test('refuses anything else, naming the pointer', () => {
    for (const value of [{}, null, 'cases']) {
      expect(() => assertArray(value, '/cases')).toThrow('/cases must be an array')
    }
  })
})

describe('assertString', () => {
  test('accepts a non-empty string', () => {
    expect(() => assertString('parse', '/cases/0/name')).not.toThrow()
  })

  test('refuses an empty string and anything else, naming the pointer', () => {
    for (const value of ['', null, 1]) {
      expect(() => assertString(value, '/cases/0/name')).toThrow(
        '/cases/0/name must be a non-empty string'
      )
    }
  })
})
