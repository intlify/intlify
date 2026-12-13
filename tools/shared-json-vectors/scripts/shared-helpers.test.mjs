import { describe, expect, test } from 'vite-plus/test'

import { compareText } from './compare-text.mjs'
import { fileDigest, pinned } from './digests.mjs'
import { frame, u64 } from './framing.mjs'
import { JsonNumber, parseJson, readNumber } from './json-number.mjs'
import { repeatedMember, repeatsMember } from './strict-json.mjs'

describe('compareText', () => {
  test('orders by UTF-8 bytes, not UTF-16 code units', () => {
    expect(compareText('B', 'a')).toBeLessThan(0)
    expect(compareText('\uff61', '\u{1f600}')).toBeLessThan(0)
    expect(['\u{1f600}', '\uff61'].toSorted(compareText)).toEqual(['\uff61', '\u{1f600}'])
  })

  test('gives zero for the same text', () => {
    expect(compareText('ja-JP', 'ja-JP')).toBe(0)
  })
})

describe('fileDigest', () => {
  test('writes sha256 and the lowercase hexadecimal digest', () => {
    expect(fileDigest(Buffer.alloc(0))).toBe(
      'sha256:e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855'
    )
  })
})

describe('pinned', () => {
  const digest = `sha256:${'0'.repeat(64)}`

  test('reads the digest a crate-visible constant pins', () => {
    const source = `pub(crate) const SCHEMA_DIGEST: &str =\n    "${digest}";\n`
    expect(pinned(source, 'SCHEMA_DIGEST')).toBe(digest)
  })

  test('gives undefined for a missing or public constant', () => {
    expect(pinned(`pub const SCHEMA_DIGEST: &str = "${digest}";`, 'SCHEMA_DIGEST')).toBeUndefined()
    expect(pinned('', 'SCHEMA_DIGEST')).toBeUndefined()
  })
})

describe('u64', () => {
  test('writes eight big-endian bytes', () => {
    expect(u64(258)).toEqual(Buffer.from([0, 0, 0, 0, 0, 0, 1, 2]))
  })
})

describe('frame', () => {
  test('writes the tag, the eight-byte payload length, and the payload', () => {
    expect(frame(7, Buffer.from('ab'))).toEqual(
      Buffer.from([7, 0, 0, 0, 0, 0, 0, 0, 2, 0x61, 0x62])
    )
  })
})

describe('parseJson', () => {
  test('keeps the text of every number', () => {
    const value = parseJson('{"a":[1.50,-0,2e3]}')
    expect(value.a.map(number => number.source)).toEqual(['1.50', '-0', '2e3'])
    expect(value.a.every(number => number instanceof JsonNumber)).toBe(true)
  })
})

describe('readNumber', () => {
  test('reads the sign, the significant digits, and the last digit exponent', () => {
    expect(readNumber('1.50')).toEqual({ sign: 1, digits: '15', exponent: -1n })
    expect(readNumber('-120e-1')).toEqual({ sign: -1, digits: '12', exponent: 0n })
    expect(new JsonNumber('2e3').number).toEqual({ sign: 1, digits: '2', exponent: 3n })
  })

  test('reads every zero as zero', () => {
    for (const text of ['0', '-0', '0.000', '0e9']) {
      expect(readNumber(text)).toEqual({ sign: 0, digits: '', exponent: 0n })
    }
  })

  test('gives null for text that is not a JSON number', () => {
    for (const text of ['01', '.5', '1.', '+1', 'NaN', '']) {
      expect(readNumber(text)).toBeNull()
    }
  })
})

describe('repeatedMember', () => {
  test('gives the first decoded name an object repeats', () => {
    expect(repeatedMember('{"a":1,"b":{"c":1,"c":2},"a":3}')).toBe('c')
    expect(repeatedMember('{"a":1,"\\u0061":2}')).toBe('a')
  })

  test('gives undefined when names repeat only across objects', () => {
    expect(repeatedMember('[{"a":1},{"a":2}]')).toBeUndefined()
    expect(repeatedMember('{"a":{"a":1},"b":["a","a"]}')).toBeUndefined()
  })
})

describe('repeatsMember', () => {
  test('tells whether any object repeats a name', () => {
    expect(repeatsMember('{"":1,"":2}')).toBe(true)
    expect(repeatsMember('{"a":1,"b":2}')).toBe(false)
  })
})
