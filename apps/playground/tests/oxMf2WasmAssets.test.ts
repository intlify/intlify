import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { PassThrough } from 'node:stream'
import { fileURLToPath } from 'node:url'

import { afterEach, describe, expect, test, vi } from 'vite-plus/test'

import { contentTypeOf, oxMf2WasmAssets, oxMf2WasmDist } from '../vite/oxMf2WasmAssets.ts'

import type { IncomingMessage, ServerResponse } from 'node:http'

/** The directories the tests made, removed after each test. */
const made: string[] = []

afterEach(() => {
  for (const dir of made.splice(0)) {
    rmSync(dir, { recursive: true, force: true })
  }
})

function directory(): string {
  const dir = mkdtempSync(join(tmpdir(), 'ox-mf2-wasm-assets-'))
  made.push(dir)
  return dir
}

/**
 * A package `dist` directory holding both files.
 *
 * @returns The directory.
 */
function assets(): string {
  const dir = directory()
  writeFileSync(join(dir, 'ox_mf2_wasm.js'), 'export default 1\n')
  writeFileSync(join(dir, 'ox_mf2_wasm_bg.wasm'), 'wasm')
  return dir
}

type Handler = (request: IncomingMessage, response: ServerResponse, next: () => void) => void

/**
 * The middleware the plugin adds to a dev server.
 *
 * @param assetDir - Where the plugin finds the files.
 * @returns The mounted path and the handler.
 */
function middleware(assetDir: string): { path: string; handler: Handler } {
  const mounted: { path: string; handler: Handler }[] = []
  oxMf2WasmAssets(assetDir).configureServer({
    middlewares: { use: (path, handler) => mounted.push({ path, handler }) }
  })
  return mounted[0]
}

/**
 * Serve `url` and collect the response.
 *
 * @param assetDir - Where the plugin finds the files.
 * @param url - The requested path below `/dist`.
 * @returns What was written, the headers set, and whether the request was passed on.
 */
async function serve(assetDir: string, url: string) {
  const headers = new Map<string, string>()
  const body: Buffer[] = []
  const response = Object.assign(new PassThrough(), {
    headersSent: false,
    setHeader: (name: string, value: string) => headers.set(name, value),
    removeHeader: (name: string) => headers.delete(name)
  })
  response.on('data', (chunk: Buffer) => body.push(chunk))
  const next = vi.fn<() => void>()
  const ended = new Promise<void>(done => response.on('end', done))
  middleware(assetDir).handler(
    { url } as IncomingMessage,
    response as unknown as ServerResponse,
    next
  )
  if (next.mock.calls.length === 0) {
    await ended
  }
  return { body: Buffer.concat(body).toString(), headers, passed: next.mock.calls.length > 0 }
}

describe('contentTypeOf', () => {
  test('a .wasm file is WebAssembly', () => {
    expect(contentTypeOf('ox_mf2_wasm_bg.wasm')).toBe('application/wasm')
  })

  test('any other file is JavaScript', () => {
    expect(contentTypeOf('ox_mf2_wasm.js')).toBe('text/javascript; charset=utf-8')
  })
})

describe('oxMf2WasmDist', () => {
  test("is the workspace package's dist directory, wherever the process runs", () => {
    const repository = fileURLToPath(new URL('../../..', import.meta.url))
    expect(oxMf2WasmDist()).toBe(join(repository, 'packages/ox-mf2-wasm/dist'))
  })
})

describe('oxMf2WasmAssets', () => {
  test('is mounted under /dist on the dev server', () => {
    expect(middleware(assets()).path).toBe('/dist')
  })

  test('the dev server serves a file with its content type', async () => {
    const served = await serve(assets(), '/ox_mf2_wasm.js?v=1')
    expect(served).toEqual({
      body: 'export default 1\n',
      headers: new Map([['Content-Type', 'text/javascript; charset=utf-8']]),
      passed: false
    })
  })

  test('the dev server passes on a path that is not one of the files', async () => {
    expect((await serve(assets(), '/other.js')).passed).toBe(true)
  })

  test('the dev server passes on a file the package has not built', async () => {
    expect((await serve(directory(), '/ox_mf2_wasm.js')).passed).toBe(true)
  })

  test("a build copies each file beside the client's and the server's output", () => {
    const root = directory()
    const plugin = oxMf2WasmAssets(assets())
    plugin.configResolved({ root })
    plugin.closeBundle()
    for (const output of ['client', 'ssr']) {
      expect(readFileSync(join(root, 'dist', output, 'dist', 'ox_mf2_wasm.js'), 'utf8')).toBe(
        'export default 1\n'
      )
      expect(existsSync(join(root, 'dist', output, 'dist', 'ox_mf2_wasm_bg.wasm'))).toBe(true)
    }
  })

  test('nothing is copied before the configuration is resolved', () => {
    const before = directory()
    mkdirSync(join(before, 'dist'))
    const cwd = vi.spyOn(process, 'cwd').mockReturnValue(before)
    oxMf2WasmAssets(assets()).closeBundle()
    cwd.mockRestore()
    expect(existsSync(join(before, 'dist', 'client'))).toBe(false)
  })
})
