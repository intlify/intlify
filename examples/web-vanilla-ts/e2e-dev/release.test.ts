import { createHash } from 'node:crypto'
import { mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join, relative } from 'node:path'
import { fileURLToPath } from 'node:url'

import intlify from 'intlify/vite'
import { build } from 'vite-plus'
import { afterAll, beforeAll, describe, expect, test } from 'vite-plus/test'

import type { Plugin } from 'vite-plus'

// Production builds of the example, each into a directory of its own, and
// the Release manifest each writes beside its outputs. Four tests edit the
// Japanese Store while they run, one of them the configuration too, another
// edits a source, and each puts them back.

const root = fileURLToPath(new URL('..', import.meta.url))
const store = join(root, '.intlify/store/ja.json')
const translations = readFileSync(store, 'utf8')
const retranslated = translations.replace('"変更を保存中"', '"変更を保存しています"')
const unit = join(root, 'src/app.ts')
const source = readFileSync(unit, 'utf8')
const config = join(root, 'intlify.config.json')
const configuration = readFileSync(config, 'utf8')
const written: string[] = []

type Manifest = {
  format: string
  revision: string
  identity: string
  link: string
  basis: Record<string, string>
  selections: { intentId: string; locale: string; definitionLocale: string }[]
  outputs: { file: string; roles: string[]; locales?: string[]; integrity: string }[]
}

/**
 * Build the example into a directory of its own.
 *
 * @param plugins - Plugins to run after the example's own.
 * @returns The output directory.
 */
async function built(plugins: Plugin[] = []): Promise<string> {
  const outDir = mkdtempSync(join(tmpdir(), 'intlify-release-'))
  written.push(outDir)
  await build({ root, logLevel: 'silent', plugins, build: { outDir, emptyOutDir: true } })
  return outDir
}

/**
 * The Release manifest a build wrote.
 *
 * @param outDir - The build's output directory.
 * @returns The manifest.
 */
function manifestOf(outDir: string): Manifest {
  return JSON.parse(readFileSync(join(outDir, 'intlify-release.json'), 'utf8')) as Manifest
}

let first: string
let second: string

beforeAll(async () => {
  if (retranslated === translations) {
    throw new Error('the Japanese Store no longer holds the text these tests change')
  }
  first = await built()
  second = await built()
}, 120_000)

afterAll(() => {
  writeFileSync(store, translations)
  writeFileSync(unit, source)
  writeFileSync(config, configuration)
  for (const dir of written.splice(0)) {
    rmSync(dir, { recursive: true, force: true })
  }
})

/**
 * What a build that is told whether to check the pages of the dev server
 * writes.
 *
 * @param devCheck - Whether they are checked.
 * @returns Each file, by its path, and what it holds.
 */
async function writtenWith(devCheck: boolean): Promise<Record<string, string>> {
  const outDir = mkdtempSync(join(tmpdir(), 'intlify-release-'))
  written.push(outDir)
  await build({
    root,
    configFile: false,
    logLevel: 'silent',
    plugins: [intlify({ profile: 'web-app', devCheck })],
    build: { outDir, emptyOutDir: true }
  })
  const files = readdirSync(outDir, { recursive: true, withFileTypes: true })
    .filter(entry => entry.isFile())
    .map(entry => join(entry.parentPath, entry.name))
  return Object.fromEntries(
    files.map(file => [relative(outDir, file), readFileSync(file, 'latin1')])
  )
}

describe('a production build', () => {
  test('is the same whether the pages of the dev server are checked or not', async () => {
    const checked = await writtenWith(true)
    expect(Object.keys(checked)).toContain('intlify-release.json')
    expect(await writtenWith(false)).toEqual(checked)
    // It holds none of what checks them.
    const held = Object.values(checked).filter(text =>
      /intlify[./:](?:page|passed|unlocalized)/.test(text)
    )
    expect(held).toEqual([])
  }, 60_000)

  test('writes the same manifest from the same project', () => {
    const manifest = readFileSync(join(first, 'intlify-release.json'))
    expect(readFileSync(join(second, 'intlify-release.json')).equals(manifest)).toBe(true)
    expect(manifestOf(first)).toMatchObject({ format: 'intlify-web-release', revision: '0' })
  })

  test('names each file that holds a module or a unit by the digest of its bytes', () => {
    const { outputs } = manifestOf(first)
    for (const output of outputs) {
      const bytes = readFileSync(join(first, output.file))
      expect(output.integrity).toBe(`sha256:${createHash('sha256').update(bytes).digest('hex')}`)
    }
    expect(outputs.map(output => output.roles.join('+')).toSorted()).toEqual([
      'catalog+unit',
      'locale',
      'locale',
      'locale',
      'locale',
      'services'
    ])
    expect(outputs.flatMap(output => output.locales ?? []).toSorted()).toEqual([
      'en',
      'en-GB',
      'ja',
      'ru'
    ])
  })

  test('gives the catalog, each locale module and each lowered unit its link identity', () => {
    const { link, outputs } = manifestOf(first)
    for (const output of outputs.filter(output => !output.roles.includes('services'))) {
      expect(readFileSync(join(first, output.file), 'utf8')).toContain(link)
    }
    // Each lowered unit admits the link identity, naming itself; the
    // minifier may quote either with any quotation mark.
    const entry = outputs.find(output => output.roles.includes('unit'))
    expect(readFileSync(join(first, entry?.file ?? ''), 'utf8')).toMatch(
      new RegExp(`\\.admit\\(.${link}.,.src/app\\.ts.\\)`)
    )
  })

  test('records the definition each message selected in each requested locale', () => {
    const { selections } = manifestOf(first)
    const required = selections.filter(selection => selection.locale !== 'en-GB')
    expect([...new Set(required.map(selection => selection.locale))].toSorted()).toEqual([
      'en',
      'ja',
      'ru'
    ])
    for (const selection of required) {
      expect(selection.definitionLocale).toBe(selection.locale)
    }
  })

  test('records the locale a message fell back to as the locale of its definition', () => {
    const { selections } = manifestOf(first)
    const messages = selections.filter(selection => selection.locale === 'en').length
    const british = selections
      .filter(selection => selection.locale === 'en-GB')
      .map(selection => selection.definitionLocale)
    // The price, the update time, and the due date have a translation.
    expect(british.toSorted()).toEqual([
      ...Array<string>(messages - 3).fill('en'),
      ...Array<string>(3).fill('en-GB')
    ])
  })

  test('names the bytes a later plugin wrote into a chunk', async () => {
    // A plugin after intlify whose hook also runs last changes the entry.
    const changing: Plugin = {
      name: 'change-the-entry',
      generateBundle: {
        order: 'post',
        handler(_options, bundle) {
          for (const output of Object.values(bundle)) {
            if (output.type === 'chunk' && output.isEntry) {
              output.code += '\n// changed after the modules were made\n'
            }
          }
        }
      }
    }
    const dir = await built([changing])
    const { outputs } = manifestOf(dir)
    for (const output of outputs) {
      const bytes = readFileSync(join(dir, output.file))
      expect(output.integrity).toBe(`sha256:${createHash('sha256').update(bytes).digest('hex')}`)
    }
    const entry = outputs.find(output => output.roles.includes('catalog'))
    expect(readFileSync(join(dir, entry?.file ?? ''), 'utf8')).toContain(
      '// changed after the modules were made'
    )
  }, 60_000)

  test('changes its identities when a translation changes', async () => {
    const before = manifestOf(first)
    writeFileSync(store, retranslated)
    try {
      const after = manifestOf(await built())
      expect(after.basis.store).not.toBe(before.basis.store)
      expect(after.link).not.toBe(before.link)
      expect(after.identity).not.toBe(before.identity)
    } finally {
      writeFileSync(store, translations)
    }
  }, 60_000)

  test('makes every module from the project as it was where the build began', async () => {
    // While the modules are made, the Store holds something else, and the
    // configuration excludes a source.
    const excluding = configuration.replace(
      '"web-app": {',
      '"web-app": { "sources": { "exclude": ["src/*.ts"] },'
    )
    expect(excluding).not.toBe(configuration)
    const editing: Plugin = {
      name: 'edit-the-project-for-a-while',
      buildStart() {
        writeFileSync(store, retranslated)
        writeFileSync(config, excluding)
      },
      buildEnd: {
        order: 'pre',
        handler() {
          writeFileSync(store, translations)
          writeFileSync(config, configuration)
        }
      }
    }
    try {
      expect(manifestOf(await built([editing]))).toEqual(manifestOf(first))
    } finally {
      writeFileSync(store, translations)
      writeFileSync(config, configuration)
    }
  }, 60_000)

  test('stops when the Store changes after the build began, naming it', async () => {
    let isWriting = false
    const editing: Plugin = {
      name: 'edit-the-store',
      buildStart() {
        writeFileSync(store, retranslated)
      },
      renderStart() {
        isWriting = true
      }
    }
    try {
      const failure = await built([editing]).then(
        () => undefined,
        (error: unknown) => error
      )
      expect(failure).toBeInstanceOf(Error)
      const message = (failure as Error).message
      expect(message).toContain(
        'the Store changed during the build; build again from one state of the project'
      )
      // It stops once it has read its modules, not when the manifest is made.
      expect(isWriting).toBe(false)
    } finally {
      writeFileSync(store, translations)
    }
  }, 60_000)

  test('stops when a source changes before its module is made, naming the sources', async () => {
    const editing: Plugin = {
      name: 'edit-a-source',
      buildStart() {
        writeFileSync(unit, `${source}// edited\n`)
      }
    }
    try {
      await expect(built([editing])).rejects.toThrow(
        'the sources changed during the build; build again from one state of the project'
      )
    } finally {
      writeFileSync(unit, source)
    }
  }, 60_000)

  test('stops when the Store changes before the manifest is made', async () => {
    // Another plugin's generateBundle runs before the one that makes the
    // manifest, after every module and unit was made.
    const editing: Plugin = {
      name: 'edit-the-store-late',
      generateBundle() {
        writeFileSync(store, retranslated)
      }
    }
    try {
      await expect(built([editing])).rejects.toThrow(
        'the Store changed during the build; build again from one state of the project'
      )
    } finally {
      writeFileSync(store, translations)
    }
  }, 60_000)
})
