/**
 * @license MIT
 * @author kazuya kawaguchi (a.k.a. kazupon)
 */

import { existsSync, mkdirSync, rmSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'

// The files that a test gives the example while it runs.

const root = fileURLToPath(new URL('..', import.meta.url))

/**
 * Run `body` while the example has other files too, then remove them.
 *
 * @param files - What each file holds, by its path from the example's directory. A directory the example does not have is made, and removed with it.
 * @param body - What to run while they are there.
 * @returns What `body` returns.
 */
export async function adding<T>(files: Record<string, string>, body: () => Promise<T>): Promise<T> {
  const added: string[] = []
  try {
    for (const [file, text] of Object.entries(files)) {
      const path = join(root, file)
      if (existsSync(path)) {
        throw new Error(`the example has ${file} already`)
      }
      added.push(mkdirSync(join(path, '..'), { recursive: true }) ?? path)
      writeFileSync(path, text)
    }
    return await body()
  } finally {
    for (const path of added) {
      rmSync(path, { recursive: true, force: true })
    }
  }
}

/** A place that is put off, as the record of the example names it. */
export type Place = {
  /** The file it is in, by its path from the example's directory. */
  path: string
  /** The code of what is told of it. */
  kind: string
  /** The text that is told of, as the file spells it. */
  text: string
}

/**
 * The record of what is put off, for {@link adding}.
 *
 * @param places - The places.
 * @returns The file, by its path.
 */
export function deferring(places: readonly Place[]): Record<string, string> {
  const lines = [{ format: 'intlify-deferred', revision: '0' }, ...places]
  return {
    '.intlify/deferred/places.jsonl': lines.map(line => `${JSON.stringify(line)}\n`).join('')
  }
}
