import { createHash } from 'node:crypto'
import { cpSync, existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { basename, dirname, join, relative } from 'node:path'
import { fileURLToPath } from 'node:url'

import { createLogger, createServer } from 'vite-plus'
import { afterAll, beforeAll, describe, expect, test } from 'vite-plus/test'

import type { ViteDevServer } from 'vite-plus'

// Vitest's browser mode serves the page without watching files, so these
// tests start the example's own dev server, connect to it as a page does, edit
// a source unit, and read the modules the reloaded page would load.

const root = fileURLToPath(new URL('..', import.meta.url))
const app = join(root, 'src/app.ts')
// A name such as a router reads, which a file keeps everywhere.
const created = join(root, 'src/Created [id].ts')
const kept = join(root, '.intlify')
const backup = mkdtempSync(join(tmpdir(), 'intlify-dev-'))
const source = readFileSync(app, 'utf8')
const edited = source.replace("'Save'", "'Save now'")

/**
 * The line, from 1, on which `needle` starts in `text`.
 *
 * @param text - The text to search.
 * @param needle - The text to find.
 * @returns The line.
 */
function lineOf(text: string, needle: string): number {
  const at = text.indexOf(needle)
  if (at === -1) {
    throw new Error(`${JSON.stringify(needle)} is not in the text`)
  }
  return text.slice(0, at).split('\n').length
}

/** The line of the save button's text in `src/app.ts`. */
const saved = lineOf(source, "  save.textContent = 'Save'")

type Registry = { body: { entries: { intentId: { value: string }; state: string }[] } }

/** What a module that failed to build carries for the dev server to show it. */
type Failure = { message?: string; id?: string; loc?: unknown; frame?: string }

function activeIds(): string[] {
  const registry = JSON.parse(
    readFileSync(join(kept, 'registry/artifacts/registry.json'), 'utf8')
  ) as Registry
  return registry.body.entries
    .filter(entry => entry.state === 'active')
    .map(entry => entry.intentId.value)
    .toSorted((a, b) => a.localeCompare(b))
}

/**
 * Where the registry keeps its copy of a source unit.
 *
 * @param unit - The path of the unit below the project root.
 * @returns The path of the copy.
 */
function copyOf(unit: string): string {
  const digest = createHash('sha256').update(unit).digest('hex')
  return join(kept, `registry/sources/${digest.slice(0, 32)}.txt`)
}

let server: ViteDevServer
let socket: WebSocket
const warnings: string[] = []
const infos: string[] = []
let reloads = 0
/** What the dev server's watcher and the page's socket saw, to say where a wait stopped. */
const seen: string[] = []

/**
 * The module the page loads for `locale`, as the dev server serves it.
 *
 * @param locale - A requested locale.
 * @returns The module's code.
 */
async function served(locale: string): Promise<string> {
  const result = await server.transformRequest(`virtual:intlify/locale/${locale}`)
  return result?.code ?? ''
}

/**
 * What the dev server fails with when it builds the module at `url`.
 *
 * @param url - The module's URL.
 * @returns The failure, or nothing when the module builds.
 */
async function failureOf(url: string): Promise<Failure> {
  return server.transformRequest(url).then(
    () => ({}),
    (error: unknown) => error as Failure
  )
}

/**
 * Wait until `done` holds, or fail with what was seen.
 *
 * @param done - The condition to wait for.
 * @param failure - What a wait that runs out means.
 * @param ms - How long to wait.
 */
async function until(done: () => boolean, failure: string, ms: number): Promise<void> {
  const end = Date.now() + ms
  while (!done()) {
    if (Date.now() > end) {
      throw new Error(
        `${failure}; seen: ${seen.join(', ') || 'nothing'}; warnings: ${warnings.join(' | ') || 'none'}`
      )
    }
    await new Promise(resolve => setTimeout(resolve, 50))
  }
}

/**
 * Save `text` as `file`, and wait until the dev server saw that, told the page
 * to reload and does nothing more. What an edit leads to comes in parts: the
 * update says what it did, the page is told, the server logs what is new, and
 * the watcher tells of the registry's files, each of which may come late.
 *
 * @param file - An absolute path.
 * @param text - What the file holds from now on.
 */
async function save(file: string, text: string): Promise<void> {
  const before = seen.length
  const isTold = (): boolean => {
    const since = seen.slice(before)
    const edit = since.findIndex(what => what.endsWith(` ${relative(root, file)}`))
    return edit !== -1 && since.includes('socket full-reload', edit)
  }
  writeFileSync(file, text)
  await until(isTold, 'the page was not told to reload', 40_000)
  let count = 0
  while (count < seen.length) {
    count = seen.length
    await new Promise(resolve => setTimeout(resolve, 500))
  }
}

/**
 * Whether the dev server's watcher watches `file`.
 *
 * @param file - An absolute path.
 * @returns Whether it is watched.
 */
function watched(file: string): boolean {
  return server.watcher.getWatched()[dirname(file)]?.includes(basename(file)) ?? false
}

beforeAll(async () => {
  cpSync(kept, join(backup, '.intlify'), { recursive: true })
  const logger = createLogger('warn')
  logger.warn = message => {
    warnings.push(message)
  }
  logger.info = message => {
    infos.push(message)
  }
  server = await createServer({
    root,
    configFile: join(root, 'vite.config.ts'),
    customLogger: logger,
    server: { host: '127.0.0.1', port: 0 }
  })
  server.watcher.on('all', (event, path) => {
    seen.push(`${event} ${relative(root, path)}`)
  })
  await server.listen()
  const url = server.resolvedUrls?.local[0] ?? ''
  socket = new WebSocket(url.replace(/^http/, 'ws'), 'vite-hmr')
  socket.addEventListener('message', event => {
    const { type } = JSON.parse(String(event.data)) as { type: string }
    seen.push(`socket ${type}`)
    if (type === 'full-reload') {
      reloads += 1
    }
  })
  await new Promise(resolve => socket.addEventListener('open', resolve, { once: true }))
})

afterAll(async () => {
  socket.close()
  await server.close()
  writeFileSync(app, source)
  rmSync(created, { force: true })
  rmSync(kept, { recursive: true, force: true })
  cpSync(join(backup, '.intlify'), kept, { recursive: true })
  rmSync(backup, { recursive: true, force: true })
})

// What the dev server says of a message whose markup is only formatted to
// text: what it means, then how to fix it.
const MARKUP_NOT_ASSEMBLED =
  'markup-not-assembled: The message has markup, but it is only formatted to text, so the markup is never shown.\n  fix: Assemble the message into nodes with `intentNodes()` from `intlify/dom`, and put them into the element with `replaceChildren()`, or remove the markup.'

/** The warning the build gives for the Russian seats, whose translation formats `$used` as a number. */
const SEATS =
  "  the ru translation formats $used with a numeric function, which the source leaves unannotated, so a call that gives it text fails in ru alone\n    src/members.ts:29:30  'Seats used: {$used}'"

describe('before an edit', () => {
  let ja = ''

  beforeAll(async () => {
    ja = await served('ja')
    await until(() => warnings.length > 0, 'the dev server warned of nothing', 40_000)
  })

  test('ja shows the kept Japanese text', () => {
    expect(ja).toContain('保存')
  })

  test('the dev server warns of a translation that formats a parameter the source leaves unannotated', () => {
    expect(warnings.join('\n')).toContain(`1 warning(s):\n${SEATS}`)
  })
})

describe('after an edit to a source unit', () => {
  let before: string[] = []
  let en = ''
  let ja = ''

  beforeAll(async () => {
    // The dev server sees an edit only once its watcher watches the unit.
    await until(() => watched(app), 'the dev server does not watch src/app.ts', 10_000)
    before = activeIds()
    await save(app, edited)
    // The modules the reloaded page loads.
    en = await served('en')
    ja = await served('ja')
  })

  test('the page reloads once for the whole burst', () => {
    expect(reloads).toBe(1)
  })

  test('the registry keeps a copy of the edited unit', () => {
    const copy = readFileSync(copyOf('src/app.ts'), 'utf8')
    // It has marks in it, for Git to tell it from the source.
    expect(copy).not.toBe(edited)
    expect(copy.replaceAll('|', '')).toBe(edited.replaceAll('|', ''))
  })

  test('the active Intent IDs stay the same', () => {
    expect(activeIds()).toEqual(before)
  })

  test('the dev server reports the edited message alone as continued', () => {
    expect(infos).toContain(
      '[intlify] identity registry updated: 1 continued, 0 allocated, 0 retired'
    )
  })

  test('en shows the edited text', () => {
    expect(en).toContain('Save now')
  })

  // The kept Japanese text was selected for the earlier revision, so it no
  // longer stands for this one. Other messages may still use the word.
  test('ja shows the source text for the edited message', () => {
    expect(ja).toContain('Save now')
    expect(ja).not.toContain('"保存"')
  })

  test('ja keeps the other messages translated', () => {
    expect(ja).toContain('ようこそ')
  })

  test('the dev server names the message shown as source by place and text', () => {
    expect(warnings.join('\n')).toContain(
      `2 message(s) show their source text until translated (run \`intlify sync --profile web-app\`):\n  src/app.ts:${saved}:22  'Save now'  in ja\n  src/app.ts:${saved}:22  'Save now'  in ru`
    )
  })
})

describe('after a source unit is created', () => {
  let before: string[] = []

  beforeAll(async () => {
    before = activeIds()
    await save(
      created,
      "import { intent } from 'intlify'\n\nexport function render(): string {\n  return intent('Created')\n}\n"
    )
  })

  test('the registry keeps a copy of the created unit', () => {
    expect(existsSync(copyOf('src/Created [id].ts'))).toBe(true)
  })

  test('the created message gets an Intent ID of its own', () => {
    expect(activeIds()).toHaveLength(before.length + 1)
    expect(activeIds()).toEqual(expect.arrayContaining(before))
  })
})

describe('after messages whose markup is only formatted to text are written', () => {
  beforeAll(async () => {
    await save(
      created,
      "import { intent } from 'intlify'\n\nexport function render(): string {\n  return intent('Created')\n}\n\nexport function help(): string {\n  return intent('Read the {#b}docs{/b}')\n}\n\nexport function more(): string {\n  return intent('Ask {#b}us{/b}')\n}\n"
    )
    await until(
      () => warnings.some(warning => warning.includes('markup-not-assembled')),
      'the dev server did not warn of the markup',
      40_000
    )
  })

  test('the dev server warns of each kind once, at each place, and still builds', async () => {
    expect(warnings).toContain(
      `[intlify] 2 more warning(s):\n  ${MARKUP_NOT_ASSEMBLED}\n    src/Created [id].ts:8:17  'Read the {#b}docs{/b}'\n    src/Created [id].ts:12:17  'Ask {#b}us{/b}'`
    )
    await expect(server.transformRequest('virtual:intlify/locales')).resolves.not.toBeNull()
  })

  test('what the dev server warned of before is not said again', () => {
    expect(warnings.filter(warning => warning.includes('Seats used'))).toHaveLength(1)
  })
})

describe('after a message is deleted', () => {
  beforeAll(async () => {
    const source = readFileSync(created, 'utf8')
    await save(created, source.slice(0, source.indexOf('\nexport function more')))
  })

  test('the dev server names the ID it retired, with where the message was and its text', () => {
    expect(infos.at(-1)).toMatch(
      /^\[intlify\] identity registry updated: 0 continued, 0 allocated, 1 retired\n {2}retired {4}[0-9a-f]{32} {2}was at src\/Created \[id\]\.ts:12:17 {2}'Ask \{#b\}us\{\/b\}'$/
    )
  })
})

describe('after a line is written above a message that was warned of', () => {
  beforeAll(async () => {
    await save(created, `\n${readFileSync(created, 'utf8')}`)
  })

  test('the dev server does not say again what only moved', () => {
    expect(warnings.filter(warning => warning.includes('Read the {#b}docs{/b}'))).toHaveLength(1)
  })
})

describe('after an edit that needs an explicit decision', () => {
  let before: string[] = []
  let entry: Failure = {}
  let locale: Failure = {}

  beforeAll(async () => {
    before = activeIds()
    // Wrapped in intent(), the literal is no longer the element's text by
    // itself, so at the same place it means something else.
    await save(app, edited.replace("'Save now'\n", "intent('Save now')\n"))
    // The reloaded page builds its entry, which imports no intrinsic, first.
    entry = await failureOf('/src/main.ts')
    locale = await failureOf('virtual:intlify/locale/ja')
  })

  test('the dev server names the ID the edit replaced and the command that keeps it', () => {
    expect(warnings.join('\n')).toMatch(
      new RegExp(
        String.raw`the edit replaced [0-9a-f]{32} here: 'Save now'\n[\s\S]*\n {2}intlify registry confirm .*--continue src/app\.ts:${saved}:29 --from [0-9a-f]{32}\n`
      )
    )
  })

  test('the dev server also names the command that gives the declaration a new ID instead', () => {
    expect(warnings.join('\n')).toMatch(
      new RegExp(
        String.raw`To give each declaration a new ID instead, run:\n {2}intlify registry confirm .*--allocate src/app\.ts:${saved}:29\n`
      )
    )
  })

  test('the command reads the configuration and profile of the dev server from any directory', () => {
    // A path a shell would split is quoted.
    const config = join(root, 'intlify.config.json').replace(/[.*+?^${}()|[\]\\]/g, '\\$&')
    expect(warnings.join('\n')).toMatch(
      new RegExp(
        `\\n {2}intlify registry confirm --config (["']?)${config}\\1 --profile web-app --continue `
      )
    )
  })

  test('the registry stays as it was', () => {
    expect(activeIds()).toEqual(before)
  })

  test('the entry of the page fails to build on the declaration the registry does not cover', () => {
    expect(entry.id).toBe(app)
    expect(entry.loc).toEqual({ file: app, line: saved, column: 28 })
  })

  test('the failure names the update that reads the profile of the dev server', () => {
    expect(entry.message).toContain('run `intlify registry update --profile web-app`:')
  })

  test('the failure shows the declaration in a code frame', () => {
    const lines = (entry.frame ?? '').split('\n')
    const line = lines.findIndex(text => text.includes("save.textContent = intent('Save now')"))
    expect(line).toBeGreaterThan(-1)
    // The caret under the line points at the literal.
    expect(lines[line + 1]?.indexOf('^')).toBe(lines[line]?.indexOf("'Save now'"))
  })

  test('a locale module fails to build on the declaration too', () => {
    expect(locale.id).toBe(app)
    expect(locale.loc).toEqual({ file: app, line: saved, column: 28 })
  })
})

describe('after a message moves in one save', () => {
  let before: string[] = []
  let moved = 0

  beforeAll(async () => {
    before = activeIds()
    // The edited line goes below the brand's in one save: the update removes
    // a declaration and adds one that means the same.
    const line = "  save.textContent = 'Save now'\n"
    const brand = "  brand.textContent = noIntent('Intlify', 'Product name')\n"
    const text = edited.replace(line, '').replace(brand, brand + line)
    moved = lineOf(text, line)
    await save(app, text)
  })

  test('the dev server names the ID the update removed, where it was, and the command that keeps it', () => {
    expect(warnings.join('\n')).toMatch(
      new RegExp(
        String.raw`the update removed [0-9a-f]{32} from src/app\.ts:${saved}:22: 'Save now'\n[\s\S]*\n {2}intlify registry confirm .*--continue src/app\.ts:${moved}:22 --from [0-9a-f]{32}\n`
      )
    )
  })

  test('the registry stays as it was', () => {
    expect(activeIds()).toEqual(before)
  })
})

describe('after the edit is taken back', () => {
  beforeAll(async () => {
    await save(app, edited)
  })

  test('the project builds again', async () => {
    await expect(server.transformRequest('virtual:intlify/locales')).resolves.not.toBeNull()
  })

  test('what only a whole build finds is not said again', () => {
    expect(warnings.filter(warning => warning.includes('Seats used'))).toHaveLength(1)
  })
})

describe('after an edit with more to fix than a reader takes in', () => {
  let before = ''
  let entry: Failure = {}

  beforeAll(async () => {
    before = readFileSync(created, 'utf8')
    const calls = '  intent(name)\n'.repeat(100)
    await save(created, `${before}\nexport function named(name: string): void {\n${calls}}\n`)
    entry = await failureOf('/src/main.ts')
  })

  afterAll(async () => {
    await save(created, before)
  })

  test('the dev server says why nothing was updated in short, with the command that lists each', () => {
    const update = warnings.findLast(warning =>
      warning.includes('the identity registry was not updated')
    )
    expect(update).toContain('100 places in src/Created [id].ts; the first 5:\n')
    expect(update).toMatch(
      /\n {4}intlify status --path (["']?)src\/Created \[id\]\.ts\1 --config .* --profile web-app$/
    )
  })

  test('the entry of the page fails in short, with the command that lists each', () => {
    expect(entry.message).toContain('100 places in src/Created [id].ts; the first 5:\n')
    expect(entry.message).toMatch(
      /\n {4}intlify status --path (["']?)src\/Created \[id\]\.ts\1 --profile web-app$/
    )
  })
})

describe('after a module gets more at its top level than a reader takes in', () => {
  let module: Failure = {}

  beforeAll(async () => {
    const lines = Array.from({ length: 100 }, (_, n) => `console.log(intent('Line ${n}'))\n`)
    await save(created, `${readFileSync(created, 'utf8')}\n${lines.join('')}`)
    module = await failureOf('/src/Created [id].ts')
  })

  test('the module fails in short, with the command that lists each', () => {
    expect(module.message).toContain('100 places in src/Created [id].ts; the first 5:\n')
    expect(module.message).toMatch(
      /\n {4}intlify status --path (["']?)src\/Created \[id\]\.ts\1 --kind top-level-statement --profile web-app$/
    )
  })
})
