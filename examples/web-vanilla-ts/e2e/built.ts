/**
 * @license MIT
 * @author kazuya kawaguchi (a.k.a. kazupon)
 */

import { existsSync, readFileSync, statSync } from 'node:fs'
import { extname, join, normalize } from 'node:path'
import { fileURLToPath } from 'node:url'

import type { Plugin } from 'vite-plus'

// The browser tests open the example's production build from the test
// server's own origin, so a test can read what the built page requested.

/** Where the browser tests' setup builds the example for production. */
export const BUILT = fileURLToPath(new URL('../node_modules/.cache/built/', import.meta.url))

/** The path the test server serves that build at, which is the build's base too. */
export const BASE = '/built/'

/** The content type of each kind of file a production build holds. */
const TYPES: Readonly<Record<string, string>> = {
  '.html': 'text/html; charset=utf-8',
  '.js': 'text/javascript; charset=utf-8',
  '.css': 'text/css; charset=utf-8',
  '.svg': 'image/svg+xml',
  '.json': 'application/json'
}

/**
 * Serve the production build at {@link BASE} from the server of the browser
 * tests. Only a Vitest run uses it; the example's own dev server does not.
 *
 * @returns The plugin.
 */
export function servedBuild(): Plugin {
  return {
    name: 'web-vanilla-ts:served-build',
    apply: (_config, { command }) => command === 'serve' && process.env.VITEST !== undefined,
    configureServer(server) {
      server.middlewares.use(BASE.slice(0, -1), (request, response, next) => {
        const path = decodeURIComponent(new URL(request.url ?? '/', 'http://localhost').pathname)
        const file = normalize(join(BUILT, path === '/' ? 'index.html' : path))
        if (!file.startsWith(BUILT) || !existsSync(file) || !statSync(file).isFile()) {
          next()
          return
        }
        response.setHeader('Content-Type', TYPES[extname(file)] ?? 'application/octet-stream')
        response.end(readFileSync(file))
      })
    }
  }
}
