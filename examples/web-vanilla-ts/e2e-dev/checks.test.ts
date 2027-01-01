import {
  existsSync,
  mkdirSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  rmSync,
  writeFileSync
} from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'

import intlify from 'intlify/vite'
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
  const { warnings, failure } = await attempted()
  if (failure !== undefined) {
    throw failure
  }
  return warnings
}

/**
 * Build the example into a directory of its own, whether the build stops
 * or not. The directory holds `earlier.txt` before, as from a build before.
 *
 * @param input - The pages to build, when not only `index.html`.
 * @returns The directory, the warnings and the other lines the build gave, and its failure, if it stopped.
 */
async function attempted(
  input?: Record<string, string>
): Promise<{ outDir: string; warnings: string[]; infos: string[]; failure?: Error }> {
  const outDir = mkdtempSync(join(tmpdir(), 'intlify-checks-'))
  written.push(outDir)
  writeFileSync(join(outDir, 'earlier.txt'), 'earlier')
  const warnings: string[] = []
  const infos: string[] = []
  const logger = createLogger('warn')
  logger.warn = message => {
    warnings.push(message)
  }
  logger.info = message => {
    infos.push(message)
  }
  try {
    await build({
      root,
      customLogger: logger,
      build: { outDir, emptyOutDir: true, rollupOptions: input === undefined ? {} : { input } }
    })
    return { outDir, warnings, infos }
  } catch (error) {
    return { outDir, warnings, infos, failure: error as Error }
  }
}

/**
 * Run `body` while the example has other files too, then remove them.
 *
 * @param files - What each file holds, by its path from the example's directory. A directory the example does not have is made, and removed with it.
 * @param body - What to run while they are there.
 * @returns What `body` returns.
 */
async function adding<T>(files: Record<string, string>, body: () => Promise<T>): Promise<T> {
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

/** A place that is put off, as the record of the example names it. */
type Place = { path: string; kind: string; text: string }

/**
 * The record of what is put off, for {@link adding}.
 *
 * @param places - The places.
 * @returns The file, by its path.
 */
function deferring(places: readonly Place[]): Record<string, string> {
  const lines = [{ format: 'intlify-deferred', revision: '0' }, ...places]
  return {
    '.intlify/deferred/places.jsonl': lines.map(line => `${JSON.stringify(line)}\n`).join('')
  }
}

type Store = { translations: { intentRevision: string; mf2Source: string }[] }

afterAll(() => {
  for (const dir of written.splice(0)) {
    rmSync(dir, { recursive: true, force: true })
  }
})

describe('a production build', () => {
  test('says how to name the configuration when Vite has another root', async () => {
    const failure = await build({
      root: join(root, 'src'),
      configFile: false,
      logLevel: 'silent',
      plugins: [intlify()],
      build: { write: false, rollupOptions: { input: join(root, 'src/main.ts') } }
    }).then(
      () => undefined,
      (error: unknown) => error
    )
    expect(failure).toBeInstanceOf(Error)
    const message = (failure as Error).message
    expect(message).toContain(
      'create it with `intlify init --config src/intlify.config.json --target-locale <LOCALE>`'
    )
    expect(message).toContain(
      "give the plugin its path from the root of Vite, such as `intlify({ config: '../intlify.config.json' })`"
    )
  }, 60_000)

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
    expect(message).toContain('    intlify sync --profile web-app\n')
    expect(message).toContain('    intlify import --profile web-app')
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

  test('stops at text in index.html unless it is marked to stay as written', async () => {
    // The example marks its title, so it warns of nothing in the page.
    expect((await built()).join('\n')).not.toContain('index.html')
    const { outDir, failure } = await changing(
      'index.html',
      text => text.replace('<title translate="no">', '<title>'),
      () => attempted()
    )
    expect(failure?.message).toContain('1 warning(s) stop a production build')
    expect(failure?.message).toContain('Text in an HTML page')
    expect(failure?.message).toContain("index.html:6:12  'Intlify example: vanilla TypeScript'")
    // It stops before Vite empties the directory it writes to.
    expect(existsSync(join(outDir, 'earlier.txt'))).toBe(true)
  }, 60_000)

  test('stops once at the text of each page it serves', async () => {
    const about =
      '<!doctype html>\n<html lang="en">\n  <body>\n    <h1>About us</h1>\n    <img alt="Our team" src="/logo.svg" />\n  </body>\n</html>\n'
    const { failure } = await adding({ 'about.html': about }, () =>
      changing(
        'index.html',
        text => text.replace('<title translate="no">', '<title>'),
        () => attempted({ main: join(root, 'index.html'), about: join(root, 'about.html') })
      )
    )
    expect(failure?.message).toContain('3 warning(s) stop a production build')
    expect(failure?.message).toMatch(
      /index\.html:6:12 {2}'Intlify example: vanilla TypeScript'\n\s+about\.html:4:9 {2}'About us'\n\s+about\.html:5:15 {2}'Our team'/
    )
  }, 60_000)

  test('names the command that lists each text of a page there is no room for', async () => {
    const lines = Array.from({ length: 900 }, (_, n) => `    <p>Line ${n}</p>\n`).join('')
    const { failure } = await changing(
      'index.html',
      text => text.replace('</body>', `${lines}  </body>`),
      () => attempted()
    )
    expect(failure?.message).toContain('900 warning(s) stop a production build')
    expect(failure?.message).toContain('900 places in index.html; the first 5:')
    expect(failure?.message).toContain(
      '\n    intlify status --path index.html --kind page-text --profile web-app'
    )
  }, 60_000)

  test('passes the places that are put off, and stops at the others', async () => {
    const later = `export function later(name: string): string[] {
  document.querySelector('#later')!.textContent = \`Later, \${name}\`
  return ['Not settled', 'Nor is this']
}
`
    const places = [
      { path: 'src/later.ts', kind: 'sink-value-dynamic', text: '`Later, ${name}`' },
      { path: 'src/later.ts', kind: 'text-undecided', text: "'Not settled'" },
      { path: 'src/later.ts', kind: 'text-undecided', text: "'Nor is this'" }
    ]
    const buildWith = (put: readonly Place[]): ReturnType<typeof attempted> => {
      const files = { 'src/later.ts': later, ...deferring(put) }
      const useIt = (text: string): string =>
        text
          .replace("import * as page from './page'", "import { later } from './later'\n$&")
          .replace('await show(START)', '$&\nconsole.log(later(START))')
      return adding(files, () => changing('src/main.ts', useIt, () => attempted()))
    }

    const passed = await buildWith(places)
    expect(passed.failure).toBeUndefined()
    expect(passed.warnings.join('\n')).not.toContain('src/later.ts')
    expect(passed.infos.filter(line => line.includes('Deferred')).join('\n')).toMatch(
      /Deferred: 3 places in 1 file are not settled yet, so their text may be shown as written in every locale; `intlify status --deferred --profile web-app` lists them$/
    )
    const assets = join(passed.outDir, 'assets')
    const code = readdirSync(assets).filter(file => file.endsWith('.js'))
    const bundled = code.map(file => readFileSync(join(assets, file), 'utf8')).join('\n')
    for (const written of ['Later, ', 'Not settled', 'Nor is this']) {
      expect(bundled).toContain(written)
    }

    const { failure } = await buildWith(places.slice(0, 2))
    expect(failure?.message).toContain("src/later.ts:3:26  'Nor is this'")
    expect(failure?.message).not.toMatch(/Later,|Not settled/u)
  }, 60_000)

  test('passes the text of each page it serves that is put off, and stops at the other', async () => {
    const about =
      '<!doctype html>\n<html lang="en">\n  <body>\n    <h1>About us</h1>\n    <p>Our team</p>\n  </body>\n</html>\n'
    const buildWith = (texts: readonly string[]): ReturnType<typeof attempted> => {
      const put = texts.map(text => ({ path: 'about.html', kind: 'page-text', text }))
      return adding({ 'about.html': about, ...deferring(put) }, () =>
        attempted({ main: join(root, 'index.html'), about: join(root, 'about.html') })
      )
    }

    const passed = await buildWith(['About us', 'Our team'])
    expect(passed.failure).toBeUndefined()
    expect(passed.warnings.join('\n')).not.toContain('about.html')
    expect(passed.infos.join('\n')).toContain('Deferred: 2 places in 1 file are not settled yet')
    expect(readFileSync(join(passed.outDir, 'about.html'), 'utf8')).toMatch(/About us.*Our team/su)

    const { failure } = await buildWith(['About us'])
    expect(failure?.message).toContain('1 warning(s) stop a production build')
    expect(failure?.message).toContain("about.html:5:8  'Our team'")
    expect(failure?.message).not.toContain('About us')
  }, 60_000)

  test('stops at a module written in a page, whose text no analysis reads', async () => {
    const { failure } = await changing(
      'index.html',
      text =>
        text.replace(
          '</body>',
          '  <script type="module">document.title = \'Hi\'</script>\n  </body>'
        ),
      () => attempted()
    )
    expect(failure?.message).toContain('module-unread: ')
    expect(failure?.message).toMatch(/index\.html:\d+:\d+ {2}<script type="module">/)
  }, 60_000)

  /**
   * What a build stops at while the entry imports `lib/more.ts`.
   *
   * @param code - What the module holds.
   * @param entry - What the entry does with it.
   * @returns What the build says, or `undefined` when it goes on.
   */
  async function importing(code: string, entry: string): Promise<string | undefined> {
    const { failure } = await adding({ 'lib/more.ts': code }, () =>
      changing(
        'src/main.ts',
        text => `import * as more from '../lib/more.ts'\n${text}\n${entry}\n`,
        () => attempted()
      )
    )
    return failure?.message
  }

  test('stops at a module outside src that its bundle holds', async () => {
    const stopped = await importing("document.title = 'More'\nexport {}\n", 'console.log(more)')
    expect(stopped).toContain('1 warning(s) stop a production build')
    expect(stopped).toContain('lib/more.ts:1:1')
  }, 60_000)

  test('names the modules outside src by their paths, in whatever order it reads them', async () => {
    const paths = Array.from({ length: 10 }, (_, n) => `lib/${n}.ts`)
    const files = paths.map(path => [path, "document.title = 'More'\nexport {}\n"])
    const imports = paths.toReversed().map(path => `import '../${path}'\n`)
    const { failure } = await adding(Object.fromEntries(files), () =>
      changing(
        'src/main.ts',
        text => `${imports.join('')}${text}`,
        () => attempted()
      )
    )
    expect(failure?.message.match(/lib\/\d\.ts/g)).toEqual(paths)
  }, 60_000)

  test('names the pattern that excludes a module its bundle holds', async () => {
    const { failure } = await adding(
      { 'src/more.test.ts': "document.title = 'More'\nexport {}\n" },
      () =>
        changing(
          'src/main.ts',
          text => `import './more.test.ts'\n${text}`,
          () =>
            changing(
              'intlify.config.json',
              text =>
                text.replace(
                  '"web-app": {',
                  '"web-app": { "sources": { "exclude": ["**/*.test.*"] },'
                ),
              () => attempted()
            )
        )
    )
    expect(failure?.message).toContain('src/more.test.ts:1:1')
    expect(failure?.message).toContain('"**/*.test.*"')
  }, 60_000)

  test('names each statement at the top level of a module that no build can make', async () => {
    const lines = Array.from({ length: 30 }, (_, n) => `console.log(${n}, render)\n`).join('')
    const { failure } = await adding(
      { 'src/lines.ts': `import { render } from './app'\n\n${lines}` },
      () =>
        changing(
          'src/main.ts',
          text => `import './lines'\n${text}`,
          () => attempted()
        )
    )
    expect(failure?.message).toContain('a module cannot be built:')
    expect(failure?.message.match(/\n {4}src\/lines\.ts:\d+:1 /g)).toHaveLength(30)
  }, 60_000)

  test('goes on when only development uses the module', async () => {
    const stopped = await importing(
      "export function start(): void {\n  console.log('Development')\n}\n",
      // `import.meta.env.DEV` holds in a test run, whatever it builds.
      "if (import.meta.env.MODE === 'development') {\n  more.start()\n}"
    )
    expect(stopped).toBeUndefined()
  }, 60_000)

  test('stops at the module of a constant, which the bundle may hold where it is used', async () => {
    // The bundler writes so short a string where it is used, and no chunk
    // names the module it is from.
    const stopped = await importing("export const label = 'OK'\n", 'console.log(more.label)')
    expect(stopped).toContain('lib/more.ts:1:1')
  }, 60_000)
})
