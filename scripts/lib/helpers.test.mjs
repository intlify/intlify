import { describe, expect, test } from 'vite-plus/test'

import { assertEqual } from './assert-equal.mjs'
import { escapeRegExp } from './escape-regexp.mjs'
import { firstNonEmpty, readPositiveIntegerEnv } from './inputs.mjs'
import { run } from './run.mjs'

describe('firstNonEmpty', () => {
  test('skips nullish and empty values', () => {
    expect(firstNonEmpty(undefined, null, '', 'v1.0.0', 'v2.0.0')).toBe('v1.0.0')
  })

  test('gives undefined when every value is missing', () => {
    expect(firstNonEmpty(undefined, '', null)).toBeUndefined()
  })
})

describe('readPositiveIntegerEnv', () => {
  const name = 'INTLIFY_SCRIPT_HELPER_TEST_VALUE'

  test('falls back when the variable is unset or empty', () => {
    delete process.env[name]
    expect(readPositiveIntegerEnv(name, 7)).toBe(7)
    process.env[name] = ''
    expect(readPositiveIntegerEnv(name, 7)).toBe(7)
    delete process.env[name]
  })

  test('reads a positive integer', () => {
    process.env[name] = '42'
    expect(readPositiveIntegerEnv(name, 7)).toBe(42)
    delete process.env[name]
  })

  test('refuses anything but a positive integer', () => {
    for (const value of ['0', '-1', '1.5', 'ten']) {
      process.env[name] = value
      expect(() => readPositiveIntegerEnv(name, 7)).toThrow(`${name} must be a positive integer`)
    }
    delete process.env[name]
  })
})

describe('run', () => {
  test('returns when the command exits with status zero', () => {
    expect(() => run('node', ['-e', 'process.exit(0)'])).not.toThrow()
  })

  test('fails naming the command when it exits with another status', () => {
    expect(() => run('node', ['-e', 'process.exit(3)'])).toThrow('node -e process.exit(3) failed')
  })
})

describe('assertEqual', () => {
  test('accepts the same value', () => {
    expect(() => assertEqual('1.0.0', '1.0.0', 'version')).not.toThrow()
  })

  test('names both values as JSON when they differ', () => {
    expect(() => assertEqual('1.0.1', '1.0.0', 'version')).toThrow(
      'version mismatch: expected "1.0.0", got "1.0.1"'
    )
  })
})

describe('escapeRegExp', () => {
  test('makes every syntax character literal', () => {
    const text = 'v1.0.0+build.(1)[a]{2}^$|*?\\'
    expect(new RegExp(`^${escapeRegExp(text)}$`).test(text)).toBe(true)
    expect(new RegExp(escapeRegExp('a.b')).test('axb')).toBe(false)
  })
})
