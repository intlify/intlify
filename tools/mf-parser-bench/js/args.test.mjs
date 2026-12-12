import { describe, expect, test } from 'vite-plus/test'

import { parseArgs, requiredArg } from './args.mjs'

describe('parseArgs', () => {
  test('reads each option with the value after it', () => {
    expect(parseArgs(['--target', 'ox-mf2', '--iterations', '10'])).toEqual({
      target: 'ox-mf2',
      iterations: '10'
    })
  })

  test('reads a flag followed by another option or by nothing as true', () => {
    expect(parseArgs(['--warmup', '--target', 'ox-mf2', '--verbose'])).toEqual({
      warmup: 'true',
      target: 'ox-mf2',
      verbose: 'true'
    })
  })

  test('refuses an argument that is not an option', () => {
    expect(() => parseArgs(['--target', 'ox-mf2', 'stray'])).toThrow('Unexpected argument: stray')
  })
})

describe('requiredArg', () => {
  test('gives the value of a given option', () => {
    expect(requiredArg({ target: 'ox-mf2' }, 'target')).toBe('ox-mf2')
  })

  test('refuses a missing or empty option, naming it', () => {
    expect(() => requiredArg({}, 'target')).toThrow('Missing required option --target')
    expect(() => requiredArg({ target: '' }, 'target')).toThrow('Missing required option --target')
  })
})
