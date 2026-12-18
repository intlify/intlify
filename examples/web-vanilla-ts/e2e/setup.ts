/**
 * @license MIT
 * @author kazuya kawaguchi (a.k.a. kazupon)
 */

import { fileURLToPath } from 'node:url'

import { build } from 'vite-plus'

import { BASE, BUILT } from './built'

/**
 * Build the example for production, at the base the test server serves it
 * at, before the browser tests run.
 */
export default async function setup(): Promise<void> {
  const root = fileURLToPath(new URL('..', import.meta.url))
  await build({ root, base: BASE, logLevel: 'silent', build: { outDir: BUILT, emptyOutDir: true } })
}
