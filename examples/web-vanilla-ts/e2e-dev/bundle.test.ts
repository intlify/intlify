import { mkdtempSync, readdirSync, readFileSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'

import { build } from 'vite-plus'
import { afterAll, beforeAll, describe, expect, test } from 'vite-plus/test'

// A production build of the example, as `vite build` makes it, into a
// directory of its own.

const root = fileURLToPath(new URL('..', import.meta.url))
const outDir = mkdtempSync(join(tmpdir(), 'intlify-build-'))

beforeAll(async () => {
  await build({ root, logLevel: 'silent', build: { outDir, emptyOutDir: true } })
})

afterAll(() => {
  rmSync(outDir, { recursive: true, force: true })
})

/**
 * The built chunk whose name starts with `prefix`.
 *
 * @param prefix - The start of the chunk's file name.
 * @returns The chunk's code.
 */
function chunk(prefix: string): string {
  const name = readdirSync(join(outDir, 'assets')).find(file => file.startsWith(prefix))
  if (name === undefined) {
    throw new Error(`no chunk starts with ${prefix}`)
  }
  return readFileSync(join(outDir, 'assets', name), 'utf8')
}

describe('a production build', () => {
  test('keeps the services its locale modules use', () => {
    const services = chunk('services-')
    expect(services).toContain('Intl.NumberFormat')
    expect(services).toContain('Intl.PluralRules')
    expect(services).toContain('Intl.DateTimeFormat')
  })

  test('keeps the cache of the currencies a call gives', () => {
    // An amount's currency is known only when the page calls, so the
    // number formats for options a call gives, and their cache, are kept.
    const services = chunk('services-')
    expect(services).toContain('256')
    expect(services.match(/Intl\.NumberFormat/g)).toHaveLength(2)
  })

  test('leaves out the services no locale module uses', () => {
    // No selector takes an option from a call, so the plural rules for
    // such options are left out.
    const services = chunk('services-')
    expect(services.match(/Intl\.PluralRules/g)).toHaveLength(1)
    // No message names the time zone of a floating value, so nothing that
    // places one in a time zone is kept.
    expect(services).not.toContain('longOffset')
  })
})
