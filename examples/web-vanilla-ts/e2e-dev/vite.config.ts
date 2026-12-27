import { defineConfig } from 'vite-plus'

// The dev-server check runs in Node: Vitest's browser mode serves the page
// without watching files, so the tests start the example's own dev server.
export default defineConfig({
  test: {
    include: ['e2e-dev/**/*.test.ts'],
    // The hooks, and the tests that open a page, start a dev server and wait
    // for its builds and updates, or for what the page says.
    hookTimeout: 60_000,
    testTimeout: 60_000,
    expect: { poll: { timeout: 10_000 } },
    // One file edits the example's sources while it runs, so a build in
    // another file runs only before or after it.
    fileParallelism: false
  }
})
