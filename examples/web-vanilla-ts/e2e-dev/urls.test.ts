import { existsSync, mkdirSync, rmSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'

import intlify from 'intlify/vite'
import { createLogger, createServer } from 'vite-plus'
import { afterAll, beforeAll, describe, expect, test } from 'vite-plus/test'

import type { ViteDevServer } from 'vite-plus'

// Units that name a unit beside them by its URL. The dev server asks where
// such a file leads as it asks where an import through an alias does, which
// Intlify stops at. The example has these units while the tests run.

const root = fileURLToPath(new URL('..', import.meta.url))
const dir = join(root, 'src/urls')
const byUrl = "new URL('./worker.ts', import.meta.url)"
/** What each unit holds, by its name. */
const units: Record<string, string> = {
  worker: 'export type Id = number\nexport const id: Id = 1\n',
  written: `export const worker = ${byUrl}\n`,
  'without-extension': "export const worker = new URL('./worker', import.meta.url)\n",
  'from-the-root': "export const worker = new URL('/src/urls/worker.ts', import.meta.url)\n",
  'through-an-alias': "export const worker = new URL('@/urls/worker.ts', import.meta.url)\n",
  'with-its-types': `import { Id } from '@/urls/worker'\nexport const worker = (id: Id) => [id, ${byUrl}]\n`,
  'with-its-values': `import { id } from '@/urls/worker'\nexport const worker = [id, ${byUrl}]\n`,
  'with-a-dynamic-import': `export const worker = [() => import('@/urls/worker'), ${byUrl}]\n`
}

let server: ViteDevServer | undefined
/** Whether this run made the directory, which it then removes. */
let made = false

beforeAll(async () => {
  if (existsSync(dir)) {
    throw new Error(`${dir} is there; remove it if an earlier run of these tests left it`)
  }
  mkdirSync(dir)
  made = true
  for (const [name, text] of Object.entries(units)) {
    writeFileSync(join(dir, `${name}.ts`), text)
  }
  server = await createServer({
    root,
    configFile: false,
    customLogger: createLogger('silent'),
    plugins: [intlify()],
    resolve: { alias: { '@': join(root, 'src') } },
    server: { middlewareMode: true, ws: false },
    appType: 'custom'
  })
})

afterAll(async () => {
  try {
    await server?.close()
  } finally {
    if (made) {
      rmSync(dir, { recursive: true, force: true })
    }
  }
})

describe('the dev server', () => {
  test.each([
    'written',
    'without-extension',
    'from-the-root',
    'through-an-alias',
    'with-its-types'
  ])('serves a unit that names another by its URL: %s', async name => {
    const served = await server?.transformRequest(`/src/urls/${name}.ts`)
    expect(served?.code).toContain('new URL("/src/urls/worker.ts", ')
  })

  test.each(['with-its-values', 'with-a-dynamic-import'])(
    'stops at a unit that imports it through an alias too: %s',
    async name => {
      await expect(server?.transformRequest(`/src/urls/${name}.ts`)).rejects.toThrow(
        `src/urls/${name}.ts imports the source unit src/urls/worker.ts through an alias`
      )
    }
  )
})
