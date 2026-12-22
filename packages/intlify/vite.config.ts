import { defineConfig } from 'vite-plus'

export default defineConfig({
  pack: {
    entry: [
      'src/index.ts',
      'src/dev.ts',
      'src/dom.ts',
      'src/runtime.ts',
      'src/vite.ts',
      // What the plugin serves to the pages of the dev server.
      'src/page.ts',
      'src/passed.ts'
    ],
    fixedExtension: false,
    // The native binding is built into the same directory.
    clean: false,
    external: [/^virtual:intlify\//, 'vite']
  },
  test: {
    // The tests in `tests/dom` need a browser; `test:dom` runs them.
    include: ['tests/*.test.ts']
  }
})
