/**
 * The ox-mf2 WASM files the playground loads from `/dist`: served from the
 * package on the dev server, and copied beside each build's output.
 *
 * @module
 */

import { copyFileSync, createReadStream, existsSync, mkdirSync } from 'node:fs'
import { createRequire } from 'node:module'
import { basename, dirname, join } from 'node:path'

import type { IncomingMessage, ServerResponse } from 'node:http'

/** The package's files the playground loads. */
export const OX_MF2_WASM_ASSET_NAMES: readonly string[] = ['ox_mf2_wasm.js', 'ox_mf2_wasm_bg.wasm']

/** The build outputs each file is copied into, below the Vite root's `dist`. */
const OUTPUT_DIRECTORIES = ['client', 'ssr']

/**
 * The dev server, as far as the plugin uses it.
 */
type DevServer = {
  /** The server's middleware stack. */
  middlewares: {
    use(
      path: string,
      handler: (request: IncomingMessage, response: ServerResponse, next: () => void) => void
    ): void
  }
}

/**
 * The `dist` directory of the ox-mf2 WASM package, found as Node resolves the
 * package from this file.
 *
 * @returns The directory's path.
 */
export function oxMf2WasmDist(): string {
  const require = createRequire(import.meta.url)
  return join(dirname(require.resolve('@intlify/ox-mf2-wasm/package.json')), 'dist')
}

/**
 * The content type a file is served with.
 *
 * @param filename - The file's name.
 * @returns WebAssembly for a `.wasm` file, and JavaScript otherwise.
 */
export function contentTypeOf(filename: string): string {
  return filename.endsWith('.wasm') ? 'application/wasm' : 'text/javascript; charset=utf-8'
}

/**
 * Create the plugin.
 *
 * @param assetDir - Where the files are (default: the package's `dist`).
 * @returns The Vite plugin.
 */
export function oxMf2WasmAssets(assetDir: string = oxMf2WasmDist()) {
  let root: string | undefined

  return {
    name: 'ox-mf2-wasm-assets',
    configResolved(config: { readonly root: string }) {
      root = config.root
    },
    configureServer(server: DevServer) {
      server.middlewares.use('/dist', (request, response, next) => {
        const pathname = decodeURIComponent((request.url ?? '').split('?')[0] ?? '')
        const filename = basename(pathname)

        if (!OX_MF2_WASM_ASSET_NAMES.includes(filename)) {
          next()
          return
        }

        const file = join(assetDir, filename)
        if (!existsSync(file)) {
          next()
          return
        }

        response.setHeader('Content-Type', contentTypeOf(filename))
        const stream = createReadStream(file)
        stream.on('error', () => {
          if (response.headersSent) {
            response.destroy()
            return
          }

          response.removeHeader('Content-Type')
          next()
        })
        stream.pipe(response)
      })
    },
    closeBundle() {
      if (root === undefined) {
        return
      }
      for (const filename of OX_MF2_WASM_ASSET_NAMES) {
        for (const outputDirectory of OUTPUT_DIRECTORIES) {
          const targetDir = join(root, 'dist', outputDirectory, 'dist')

          mkdirSync(targetDir, { recursive: true })
          copyFileSync(join(assetDir, filename), join(targetDir, filename))
        }
      }
    }
  }
}
