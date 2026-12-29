import { readFileSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'

import { createServer } from 'vite-plus'
import { afterAll, afterEach, beforeAll, describe, expect, test, vi } from 'vite-plus/test'

import type { ViteDevServer } from 'vite-plus'

// A dev server that no one tells of a change, as its watcher leaves the
// project's directory out, or watches nothing. It finds out by itself where a
// page loads, and where an open page asks for a module made of the project.
// One that may update no page is told, and has none loaded again.

const root = fileURLToPath(new URL('..', import.meta.url))
const unit = join(root, 'src/members.ts')
const source = readFileSync(unit, 'utf8')
const locales = ['ja', 'ru'] as const
/** The translation of the save button's text into each locale, and another. */
const texts = { ja: ['"保存"', '"保存する"'], ru: ['"Сохранить"', '"Записать"'] } as const
const storeOf = (locale: string): string => join(root, `.intlify/store/${locale}.json`)
const translations = Object.fromEntries(
  locales.map(locale => [locale, readFileSync(storeOf(locale), 'utf8')])
)

let server: ViteDevServer
/** The server that may update no page. */
let still: ViteDevServer
/** What the server sent its pages. */
let send: ReturnType<typeof vi.spyOn>

/**
 * Start a dev server of the example that watches nothing.
 *
 * @param hmr - Whether it may update an open page.
 * @returns The server.
 */
function start(hmr: boolean): Promise<ViteDevServer> {
  return createServer({
    root,
    configFile: join(root, 'vite.config.ts'),
    logLevel: 'silent',
    server: { middlewareMode: true, watch: null, ...(hmr ? {} : { hmr }) }
  })
}

/**
 * Translate the save button's text into `locale` otherwise.
 *
 * @param locale - The locale.
 */
function retranslate(locale: (typeof locales)[number]): void {
  const [before, after] = texts[locale]
  writeFileSync(storeOf(locale), translations[locale].replace(before, after))
}

/**
 * Load the page of the example, and the module of the locale it shows.
 *
 * @param from - The server.
 */
async function load(from = server): Promise<void> {
  await from.transformIndexHtml('/index.html', readFileSync(join(root, 'index.html'), 'utf8'))
  await moduleOf('ja', from)
}

/**
 * The module a page is given for `locale`.
 *
 * @param locale - The locale.
 * @param from - The server.
 * @returns The module's code.
 */
async function moduleOf(locale: string, from = server): Promise<string> {
  const result = await from.transformRequest(`virtual:intlify/locale/${locale}`)
  return result?.code ?? ''
}

beforeAll(async () => {
  server = await start(true)
  send = vi.spyOn(server.ws, 'send')
  still = await start(false)
})

afterEach(() => {
  writeFileSync(unit, source)
  for (const locale of locales) {
    writeFileSync(storeOf(locale), translations[locale])
  }
})

afterAll(async () => {
  await server.close()
  await still.close()
})

describe('after a source changed and no one told the dev server', () => {
  test('an open page that asks for it first then is given it as it is, and loads again', async () => {
    await load()
    send.mockClear()
    writeFileSync(unit, `${source}\nexport const isEdited = true\n`)
    const result = await server.transformRequest('/src/members.ts')
    expect(result?.code).toContain('isEdited')
    await expect.poll(() => send.mock.calls).toEqual([[{ type: 'full-reload' }]])
  })
})

describe('after an import that no one told the dev server of', () => {
  test('a page that loads shows the new translations', async () => {
    await load()
    expect(await moduleOf('ja')).not.toContain('保存する')
    retranslate('ja')
    await load()
    expect(await moduleOf('ja')).toContain('保存する')
  })

  test('a page that loads has no open one loaded again, as it may take its place', async () => {
    await load()
    send.mockClear()
    retranslate('ja')
    await load()
    await new Promise(resolve => {
      setTimeout(resolve, 300)
    })
    expect(send.mock.calls).toEqual([])
  })

  test('an open page is given the new ones for a locale it first shows, and loads again', async () => {
    await load()
    send.mockClear()
    retranslate('ru')
    expect(await moduleOf('ru')).toContain('Записать')
    await expect.poll(() => send.mock.calls).toEqual([[{ type: 'full-reload' }]])
  })
})

describe('after an import that a server which may update no page was told of', () => {
  test('an open page goes on with the translations there were, until a page loads', async () => {
    await load(still)
    retranslate('ru')
    still.watcher.emit('change', storeOf('ru'))
    expect(await moduleOf('ru', still)).toContain('Сохранить')
    await load(still)
    expect(await moduleOf('ru', still)).toContain('Записать')
  })
})
