import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'

import { build, createLogger } from 'vite-plus'
import { afterAll, describe, expect, test } from 'vite-plus/test'

// Production builds of the example with work left to do, each into a
// directory of its own. Each test changes a file of the example while it
// runs and puts it back.

const root = fileURLToPath(new URL('..', import.meta.url))
const written: string[] = []

/**
 * Build the example into a directory of its own.
 *
 * @returns The warnings the build gave.
 */
async function built(): Promise<string[]> {
  const outDir = mkdtempSync(join(tmpdir(), 'intlify-checks-'))
  written.push(outDir)
  const warnings: string[] = []
  const logger = createLogger('warn')
  logger.warn = message => {
    warnings.push(message)
  }
  await build({ root, customLogger: logger, build: { outDir, emptyOutDir: true } })
  return warnings
}

/**
 * Run `body` with a file of the example changed, then put the file back.
 *
 * @param file - The file, from the example's directory.
 * @param change - What the file becomes, from what it is.
 * @param body - What to run while it is changed.
 * @returns What `body` returns.
 */
async function changing<T>(
  file: string,
  change: (text: string) => string,
  body: () => Promise<T>
): Promise<T> {
  const path = join(root, file)
  const text = readFileSync(path, 'utf8')
  const changed = change(text)
  if (changed === text) {
    throw new Error(`${file} no longer holds what this test changes`)
  }
  writeFileSync(path, changed)
  try {
    return await body()
  } finally {
    writeFileSync(path, text)
  }
}

type Store = { translations: { intentRevision: string; mf2Source: string }[] }

afterAll(() => {
  for (const dir of written.splice(0)) {
    rmSync(dir, { recursive: true, force: true })
  }
})

describe('a production build', () => {
  test('names each translation it cannot use, by what is wrong', async () => {
    // In Japanese, the welcome is missing, the save button is translated
    // only in an earlier revision, and the greeting names another parameter.
    const failure = await changing(
      '.intlify/store/ja.json',
      text => {
        const store = JSON.parse(text) as Store
        store.translations = store.translations.filter(
          translation => translation.mf2Source !== 'ようこそ'
        )
        for (const translation of store.translations) {
          if (translation.mf2Source === '保存') {
            translation.intentRevision = `sha256:${'0'.repeat(64)}`
          }
          if (translation.mf2Source === 'こんにちは、{$name}さん！') {
            translation.mf2Source = 'こんにちは、{$nom}さん！'
          }
        }
        return `${JSON.stringify(store, null, 2)}\n`
      },
      () =>
        built().then(
          () => undefined,
          (error: unknown) => error
        )
    )
    expect(failure).toBeInstanceOf(Error)
    const message = (failure as Error).message
    expect(message).toContain('1 translation is missing, 1 is stale, and 1 is not valid.')
    expect(message).toMatch(/'Welcome'\s+in ja: missing\n/)
    expect(message).toMatch(
      /'Save'\s+in ja: stale, as the message changed since it was translated\n/
    )
    expect(message).toContain(
      "in ja: not valid, as its parameters ($nom) are not the message's ($name)"
    )
    expect(message).toContain('    intlify sync\n')
    expect(message).toContain('    intlify import')
  }, 60_000)

  test('warns of an order for a locale that may not fall back', async () => {
    const warnings = await changing(
      'intlify.config.json',
      text => text.replace('{ "en-GB": ["en"] }', '{ "en-GB": ["en"], "ja": ["en"] }'),
      built
    )
    const warned = warnings.join('\n')
    expect(warned).toContain('intlify.config.json:10:45  (messageFallback.ja)  "ja"')
    expect(warned).toContain('`coverage` requires a translation of each message into `ja`')
  }, 60_000)

  test('warns of text in index.html unless it is marked to stay as written', async () => {
    // The example marks its title, so it warns of nothing in the page.
    expect((await built()).join('\n')).not.toContain('index.html')
    const warnings = await changing(
      'index.html',
      text => text.replace('<title translate="no">', '<title>'),
      built
    )
    const warned = warnings.join('\n')
    expect(warned).toContain("index.html:6:12  'Intlify example: vanilla TypeScript'")
    expect(warned).toContain('Text in `index.html` is not read')
  }, 60_000)
})
