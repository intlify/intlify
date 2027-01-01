import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'

import intlify from 'intlify/vite'
import { build, createLogger, createServer } from 'vite-plus'
import { afterAll, beforeAll, describe, expect, test } from 'vite-plus/test'

import type { ViteDevServer } from 'vite-plus'

// The example's configuration, in which British English falls back to the
// source text, with one more locale: the Japanese of Japan, which falls back
// to the Japanese translations. It has one translation of its own while these
// tests run.

const root = fileURLToPath(new URL('..', import.meta.url))
const config = join(root, 'intlify.fallback.config.json')
const store = join(root, '.intlify/store')
const regional = join(store, 'ja-JP.json')
/** The command that shows each message, for a configuration of these tests. */
const STATUS = '`intlify status --path \\. .*intlify\\.(?:fallback|many)\\.config\\.json`'
/** What these tests wrote, to remove after them. */
const written: string[] = []

type Profile = {
  requestedLocales: string[]
  messageFallback: Record<string, (string | { kind: string })[]>
  coverage: { rules: { requestedLocales: string[]; mode: string }[] }
}
type Selection = { intentId: string; locale: string; definitionLocale: string }
type Store = { locale: string; translations: { definitionLocale: string; mf2Source: string }[] }

/** What a build or the dev server logged, each after its level. */
type Logged = string[]

/**
 * A logger that keeps what it is given.
 *
 * @param logged - Where to keep it.
 * @returns The logger.
 */
function keeping(logged: Logged): ReturnType<typeof createLogger> {
  const logger = createLogger('info')
  logger.info = message => {
    logged.push(`info ${message}`)
  }
  logger.warn = message => {
    logged.push(`warn ${message}`)
  }
  return logger
}

/**
 * Build the example with the configuration of these tests.
 *
 * @returns The Release manifest's text, the Japanese modules it holds, and what the build logged.
 */
async function built(): Promise<{ manifest: string; module: string; logged: Logged }> {
  const outDir = mkdtempSync(join(tmpdir(), 'intlify-fallback-'))
  written.push(outDir)
  const logged: Logged = []
  await build({
    root,
    configFile: false,
    customLogger: keeping(logged),
    plugins: [intlify({ config })],
    build: { outDir, emptyOutDir: true }
  })
  const manifest = readFileSync(join(outDir, 'intlify-release.json'), 'utf8')
  const { outputs } = JSON.parse(manifest) as { outputs: { file: string; locales?: string[] }[] }
  const file = outputs.find(output => output.locales?.includes('ja-JP'))?.file ?? ''
  return { manifest, module: readFileSync(join(outDir, file), 'utf8'), logged }
}

/**
 * Write a file these tests make, unless one is there.
 *
 * @param path - Its path.
 * @param content - What it holds, as JSON.
 */
function writeNew(path: string, content: unknown): void {
  if (existsSync(path)) {
    throw new Error(`${path} is there; remove it if an earlier run of these tests left it`)
  }
  written.push(path)
  writeFileSync(path, JSON.stringify(content))
}

beforeAll(() => {
  const own = JSON.parse(readFileSync(join(root, 'intlify.config.json'), 'utf8')) as {
    profiles: Record<string, Profile>
  }
  const profile = own.profiles['web-app']
  profile.requestedLocales.push('ja-JP')
  profile.messageFallback['ja-JP'] = ['ja', { kind: 'intent-source-locale' }]
  profile.coverage.rules.push({ requestedLocales: ['ja-JP'], mode: 'fallback-allowed' })
  writeNew(config, own)
  const japanese = JSON.parse(readFileSync(join(store, 'ja.json'), 'utf8')) as Store
  const save = japanese.translations.find(translation => translation.mf2Source === '保存')
  if (save === undefined) {
    throw new Error('the Japanese Store no longer holds the text these tests change')
  }
  writeNew(regional, {
    ...japanese,
    locale: 'ja-JP',
    translations: [{ ...save, definitionLocale: 'ja-JP', mf2Source: '保存する' }]
  })
})

afterAll(() => {
  for (const path of written.splice(0)) {
    rmSync(path, { recursive: true, force: true })
  }
})

describe('a production build', () => {
  let result: Awaited<ReturnType<typeof built>>

  beforeAll(async () => {
    result = await built()
  })

  test('shows a message in the locale its own falls back to, where it has no translation', () => {
    expect(result.module).toContain('保存する')
    expect(result.module).toContain('ようこそ')
  })

  test('records the locale of each definition it selected', () => {
    const { selections } = JSON.parse(result.manifest) as { selections: Selection[] }
    const shown = selections
      .filter(selection => selection.locale === 'ja-JP')
      .map(selection => selection.definitionLocale)
    const messages = selections.filter(selection => selection.locale === 'ja').length
    expect(shown.toSorted()).toEqual([...Array<string>(messages - 1).fill('ja'), 'ja-JP'])
  })

  test('says how many messages of each locale fall back, and warns of nothing for it', () => {
    const { selections } = JSON.parse(result.manifest) as { selections: Selection[] }
    const messages = selections.filter(selection => selection.locale === 'ja').length - 1
    const said = result.logged.filter(message => message.includes('falls back'))
    expect(said).toHaveLength(1)
    expect(said[0]).toMatch(/^info /)
    expect(said[0]).toMatch(/en-GB falls back to en for \d+ messages\n/)
    expect(said[0]).toMatch(
      new RegExp(`  ja-JP falls back to ja for ${messages} messages\\n  ${STATUS} shows each$`)
    )
  })

  test('writes the same manifest from the same project', async () => {
    const { manifest } = await built()
    expect(manifest).toBe(result.manifest)
  })
})

describe('the dev server', () => {
  let server: ViteDevServer
  const logged: Logged = []

  beforeAll(async () => {
    server = await createServer({
      root,
      configFile: false,
      customLogger: keeping(logged),
      plugins: [intlify({ config })],
      server: { middlewareMode: true, ws: false },
      appType: 'custom'
    })
  })

  afterAll(async () => {
    await server.close()
  })

  test('shows a message in the locale its own falls back to, where it has no translation', async () => {
    const module = await server.transformRequest('virtual:intlify/locale/ja-JP')
    expect(module?.code).toContain('保存する')
    expect(module?.code).toContain('ようこそ')
  })

  test('says how many messages of each locale fall back, and reports none as untranslated', async () => {
    await server.transformRequest('virtual:intlify/locales')
    expect(logged.filter(message => message.includes('falls back'))).toEqual([
      expect.stringMatching(
        new RegExp(
          `^info \\[intlify\\] en-GB falls back to en for \\d+ messages\\n  ja-JP falls back to ja for \\d+ messages\\n  ${STATUS} shows each$`
        )
      )
    ])
    expect(logged.filter(message => message.includes('show their source text'))).toEqual([])
  })
})

describe('a dev server of very many locales that fall back', () => {
  test('says so of the first, and how many more there are', async () => {
    const own = JSON.parse(readFileSync(config, 'utf8')) as { profiles: Record<string, Profile> }
    const profile = own.profiles['web-app']
    const letter = (n: number): string => String.fromCodePoint(97 + n)
    const locales = Array.from(
      { length: 200 },
      (_, n) => letter(Math.floor(n / 26)) + letter(n % 26)
    )
      .filter(locale => !profile.requestedLocales.includes(locale))
      .slice(0, 150)
    for (const locale of locales) {
      profile.requestedLocales.push(locale)
      profile.messageFallback[locale] = ['en']
    }
    profile.coverage.rules.push({ requestedLocales: locales, mode: 'fallback-allowed' })
    const many = join(root, 'intlify.many.config.json')
    writeNew(many, own)
    const logged: Logged = []
    const server = await createServer({
      root,
      configFile: false,
      customLogger: keeping(logged),
      plugins: [intlify({ config: many })],
      server: { middlewareMode: true, ws: false },
      appType: 'custom'
    })
    try {
      await server.transformRequest('virtual:intlify/locales')
    } finally {
      await server.close()
    }
    expect(logged.filter(message => message.includes('falls back'))).toEqual([
      expect.stringMatching(
        new RegExp(`^info (?:.*\\n){5}  147 more locales fall back\\n  ${STATUS} shows each$`)
      )
    ])
  })
})

describe('a dev server whose watcher tells of nothing', () => {
  let server: ViteDevServer

  beforeAll(async () => {
    server = await createServer({
      root,
      configFile: false,
      customLogger: keeping([]),
      plugins: [intlify({ config })],
      server: { middlewareMode: true, ws: false, watch: null },
      appType: 'custom'
    })
  })

  afterAll(async () => {
    await server.close()
  })

  test('shows a translation as it is where the page loads', async () => {
    // The first module has the project read.
    await server.transformRequest('virtual:intlify/locale/ja')
    writeFileSync(regional, readFileSync(regional, 'utf8').replace('保存する', '保存します'))
    await server.transformIndexHtml('/', readFileSync(join(root, 'index.html'), 'utf8'))
    const module = await server.transformRequest('virtual:intlify/locale/ja-JP')
    expect(module?.code).toContain('保存します')
  })
})
