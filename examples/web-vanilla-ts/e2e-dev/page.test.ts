import { mkdirSync, rmSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'

import intlify from 'intlify/vite'
import { chromium } from 'playwright'
import { createLogger, createServer } from 'vite-plus'
import { afterAll, afterEach, beforeAll, describe, expect, test } from 'vite-plus/test'

import type { UnlocalizedText } from 'intlify/dev'
import type { IntlifyOptions } from 'intlify/vite'
import type { Browser, Page } from 'playwright'
import type { ServerOptions } from 'vite-plus'

// The example on its own dev server, opened in a browser as a visitor does,
// and what the check of the running page says in the page's console and in
// the server's log.

const root = fileURLToPath(new URL('..', import.meta.url))
const closing: (() => Promise<void>)[] = []
let browser: Browser

/** The page, with the warnings of its console and of the server's log, the errors of the log, and what else it told. */
type Opened = { page: Page; said: string[]; logged: string[]; failed: string[]; told: string[] }

/**
 * Open the example on a dev server of its own.
 *
 * @param options - What the plugin takes besides the configuration.
 * @param options.devCheck - Whether the page is checked.
 * @param serving - How the server serves it, and whether it logs what a page's console says.
 * @param serving.base - The base path.
 * @param serving.bundledDev - Whether it bundles the page.
 * @param serving.forwardConsole - What Vite logs of the console.
 * @returns The page, once the example has shown its text.
 */
async function opened(
  options: Pick<IntlifyOptions, 'devCheck'> = {},
  serving: { base?: string; bundledDev?: boolean } & Pick<ServerOptions, 'forwardConsole'> = {}
): Promise<Opened> {
  const { base = '/', bundledDev = false, forwardConsole = false } = serving
  const logged: string[] = []
  const failed: string[] = []
  const told: string[] = []
  const logger = createLogger('warn')
  logger.warn = message => {
    logged.push(message)
  }
  logger.error = message => {
    failed.push(message)
  }
  logger.info = message => {
    told.push(message)
  }
  const server = await createServer({
    root,
    base,
    configFile: false,
    customLogger: logger,
    experimental: { bundledDev },
    plugins: [intlify({ profile: 'web-app', ...options })],
    server: { host: '127.0.0.1', port: 0, forwardConsole }
  })
  closing.push(() => server.close())
  await server.listen()
  const page = await browser.newPage()
  closing.push(() => page.close())
  const said: string[] = []
  page.on('console', message => {
    if (message.type() === 'warning') {
      said.push(message.text())
    }
  })
  await page.goto(server.resolvedUrls?.local[0] ?? '')
  await page.waitForSelector('#save:not(:empty)')
  return { page, said, logged, failed, told }
}

/**
 * Those of `messages` that say what did not pass through Intlify.
 *
 * @param messages - The messages.
 * @returns The ones that do.
 */
function reports(messages: readonly string[]): string[] {
  return messages.filter(message => message.includes('did not pass through Intlify'))
}

/**
 * Wait until the page's console and the server's log have each said, once,
 * what did not pass through Intlify. Either may be heard of first.
 *
 * @param opened - The page, with what the two said.
 */
async function saidInBoth({ said, logged }: Opened): Promise<void> {
  await expect.poll(() => [said, logged].map(each => reports(each).length)).toEqual([1, 1])
}

/**
 * Wait for longer than a text has to be on the page before it is said.
 *
 * @param page - The page.
 */
async function forLongEnough(page: Page): Promise<void> {
  await page.evaluate(() => new Promise(resolve => setTimeout(resolve, 500)))
}

/**
 * Write text on the page past Intlify, in an element and in an attribute.
 *
 * @param page - The page.
 */
async function writePast(page: Page): Promise<void> {
  await page.evaluate(() => {
    const status = document.createElement('p')
    status.id = 'past'
    status.textContent = '100%s saved'
    status.title = 'All of it'
    document.body.append(status)
  })
}

/** What {@link writePast} writes, as a report lists it. */
const PAST = "\n    p#past  (title)  'All of it'\n    p#past  '100%s saved'"

/**
 * The text of the page that did not pass through Intlify, as a test that
 * opens the page asks for it.
 *
 * @param page - The page.
 * @param locale - The locale the page shows; any without it.
 * @returns The texts.
 */
async function unlocalizedText(page: Page, locale?: string): Promise<UnlocalizedText[]> {
  // As text: a test runner may rewrite an `import()` in a function it runs.
  return page.evaluate(
    `import('/@id/intlify/dev').then(dev => dev.unlocalizedText(${JSON.stringify({ locale })}))`
  )
}

beforeAll(async () => {
  browser = await chromium.launch()
})

afterEach(async () => {
  for (const close of closing.splice(0).toReversed()) {
    await close()
  }
})

afterAll(async () => {
  await browser.close()
})

describe('the check of the running page', () => {
  test('says nothing of the example, in any of its locales', async () => {
    const { page, said, logged } = await opened()
    for (const [button, locale] of [
      ['日本語', 'ja'],
      ['Русский', 'ru'],
      ['English (UK)', 'en-GB'],
      ['English', 'en']
    ]) {
      await page.getByRole('button', { name: button, exact: true }).click()
      await page.waitForFunction(lang => document.documentElement.lang === lang, locale)
      expect(await unlocalizedText(page, locale)).toEqual([])
      await forLongEnough(page)
    }
    expect(reports(said)).toEqual([])
    expect(reports(logged)).toEqual([])
  })

  test('names what is written past Intlify, in the console and in the log', async () => {
    const example = await opened()
    const { page, said, logged } = example
    await writePast(page)
    await saidInBoth(example)
    const [report] = reports(said)
    expect(report).toMatch(/^\[intlify\] 2 text\(s\) on \/ in en did not pass through Intlify/)
    expect(report.endsWith(PAST)).toBe(true)
    expect(reports(logged)).toEqual([report])
    expect(await unlocalizedText(page, 'en')).toEqual([
      { text: 'All of it', element: 'p#past', attribute: 'title' },
      { text: '100%s saved', element: 'p#past', attribute: null }
    ])
  })

  test('says it in the log once when Vite logs the console too', async () => {
    const example = await opened(
      {},
      { forwardConsole: { logLevels: ['warn'], unhandledErrors: false } }
    )
    const { page, said, logged } = example
    await writePast(page)
    await saidInBoth(example)
    // What the server is told of comes by the same connection.
    await page.evaluate(() => new Promise(resolve => setTimeout(resolve, 100)))
    expect(reports(logged)).toHaveLength(1)
    expect(reports(logged)[0]).toContain(reports(said)[0])
  })

  test('works on a page served below a base path', async () => {
    const example = await opened({}, { base: '/app/' })
    await writePast(example.page)
    await saidInBoth(example)
    expect(reports(example.said)[0]).toContain(' on /app/ in en ')
  })

  test('works on a page that the server bundles', async () => {
    const example = await opened({}, { bundledDev: true })
    await writePast(example.page)
    await saidInBoth(example)
    expect(reports(example.said)).toEqual(reports(example.logged))
  })

  test('works on a page whose address has a space and letters of any script', async () => {
    const file = join(root, '受信 箱.html')
    writeFileSync(file, '<!doctype html><title translate="no">Inbox</title>')
    try {
      const example = await opened()
      const { page, failed } = example
      await page.goto(new URL('受信 箱.html', page.url()).href)
      await writePast(page)
      await saidInBoth(example)
      expect(failed).toEqual([])
    } finally {
      rmSync(file, { force: true })
    }
  })

  test('says nothing of what is put off, and names what is not', async () => {
    const [record, later] = ['.intlify/deferred/places.jsonl', 'src/later.ts'].map(file =>
      join(root, file)
    )
    const put = [
      { kind: 'text-undecided', text: "'Put off'" },
      { kind: 'text-undecided', text: '`${count} left`' },
      { kind: 'markup-text', text: '`Read <a href="#${count}">the guide</a> first`' },
      // Markup that goes on in a tag, and a text that starts with the sign that ends one.
      { kind: 'markup-text-undecided', text: '>Close it' },
      { kind: 'text-unfollowed', text: 'row' },
      { kind: 'text-unfollowed', text: "'> Inbox'" }
    ].map(place => ({ path: 'src/later.ts', ...place }))
    const lines = [{ format: 'intlify-deferred', revision: '0' }, ...put]
    mkdirSync(join(record, '..'))
    writeFileSync(record, lines.map(line => `${JSON.stringify(line)}\n`).join(''))
    writeFileSync(
      later,
      `export function show(count: number): void {
  const status = document.createElement('p')
  status.append('Put off', '. ', \`\${count} left\`, '. ', ['Forgotten'].join())
  const note = document.createElement('p')
  note.innerHTML = \`Read <a href="#\${count}">the guide</a> first\`
  let row = '<button value=' + count
  row += '>Close it</button>'
  const list = document.createElement('p')
  list.innerHTML = row
  const [path, title] = [document.createElement('p'), document.createElement('p')]
  path.append('> Inbox')
  title.append(['Inbox'].join())
  document.body.append(status, note, list, path, title)
}
`
    )
    try {
      const example = await opened()
      await expect
        .poll(() => example.told.filter(line => line.includes('Deferred')))
        .toEqual([
          '[intlify] Deferred: 6 places in 1 file are not settled yet; `intlify status --deferred --profile web-app` lists them'
        ])
      // As text: a test runner may rewrite an \`import()\` in a function it runs.
      await example.page.evaluate("import('/src/later.ts').then(({ show }) => show(3))")
      await saidInBoth(example)
      const [report] = reports(example.said)
      expect(report).toContain("'Forgotten'")
      expect(report).toContain("'Inbox'")
      expect(report).not.toMatch(/Put off|left|Read|guide|first|Close|> Inbox/u)
      // A test that asks is told of each.
      const texts = (await unlocalizedText(example.page)).map(({ text }) => text)
      expect(texts).toEqual(expect.arrayContaining(['Put off', '3 left', 'the guide', 'Forgotten']))
    } finally {
      rmSync(join(record, '..'), { recursive: true, force: true })
      rmSync(later, { force: true })
    }
  })

  test('names of another page the text that is not put off alone, as the server does', async () => {
    const [record, about] = ['.intlify/deferred/places.jsonl', 'about.html'].map(file =>
      join(root, file)
    )
    const lines = [
      { format: 'intlify-deferred', revision: '0' },
      { path: 'about.html', kind: 'page-text', text: 'About us' }
    ]
    mkdirSync(join(record, '..'))
    writeFileSync(record, lines.map(line => `${JSON.stringify(line)}\n`).join(''))
    writeFileSync(
      about,
      '<!doctype html>\n<html lang="en">\n  <body>\n    <h1>About us</h1>\n    <p>Our team</p>\n  </body>\n</html>\n'
    )
    try {
      const example = await opened()
      await example.page.goto(new URL('about.html', example.page.url()).href)
      await saidInBoth(example)
      await expect.poll(() => example.logged.join('\n')).toContain("about.html:5:8  'Our team'")
      expect(reports(example.said)[0]).toContain("body > p  'Our team'")
      expect([...example.said, ...example.logged].join('\n')).not.toContain('About us')
    } finally {
      rmSync(join(record, '..'), { recursive: true, force: true })
      rmSync(about, { force: true })
    }
  })

  test.each([{ devCheck: true }, { devCheck: false }])(
    'takes what a page of a test runner holds for none of the text, with devCheck: $devCheck',
    async ({ devCheck }) => {
      const directory = join(root, 'node_modules', `.test-runner-${devCheck}`)
      mkdirSync(directory, { recursive: true })
      writeFileSync(join(directory, 'index.html'), '<!doctype html><title>Test runner</title>')
      try {
        const { page } = await opened({ devCheck })
        await page.goto(
          new URL(`node_modules/.test-runner-${devCheck}/index.html`, page.url()).href
        )
        await writePast(page)
        expect((await unlocalizedText(page)).map(({ element }) => element)).toEqual([
          'p#past',
          'p#past'
        ])
      } finally {
        rmSync(directory, { recursive: true, force: true })
      }
    }
  )

  test.each([
    { kind: 'a script', options: '' },
    { kind: 'a module', options: ", { type: 'module' }" }
  ])('leaves a worker that is $kind running', async ({ options }) => {
    const [starting, worker] = ['ready.ts', 'ready-worker.ts'].map(name => join(root, 'src', name))
    writeFileSync(
      starting,
      `export const ready = new Promise((resolve, reject) => {
  const worker = new Worker(new URL('./ready-worker.ts', import.meta.url)${options})
  worker.addEventListener('message', ({ data }) => resolve(data))
  worker.addEventListener('error', ({ message }) => reject(new Error(message)))
  worker.postMessage(3)
})
`
    )
    writeFileSync(
      worker,
      `import { noIntent } from 'intlify'

addEventListener('message', ({ data }) => {
  postMessage(noIntent(\`\${data} items ready\`, 'data for the page'))
})
`
    )
    try {
      const { page } = await opened()
      // The page is loaded again if the server hears of the new files late.
      await expect
        .poll(() => page.evaluate("import('/src/ready.ts').then(({ ready }) => ready)"), {
          timeout: 5000
        })
        .toBe('3 items ready')
    } finally {
      rmSync(starting, { force: true })
      rmSync(worker, { force: true })
    }
  })

  test('says nothing with devCheck off, and a test may still ask', async () => {
    const { page, said, logged } = await opened({ devCheck: false })
    await writePast(page)
    expect(await unlocalizedText(page, 'en')).toHaveLength(2)
    await forLongEnough(page)
    expect(reports(said)).toEqual([])
    expect(reports(logged)).toEqual([])
  })
})
