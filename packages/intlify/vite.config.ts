import { defineConfig } from 'vite-plus'

export default defineConfig({
  pack: {
    entry: ['src/index.ts', 'src/runtime.ts', 'src/vite.ts'],
    fixedExtension: false,
    // The native binding is built into the same directory.
    clean: false,
    external: [/^virtual:intlify\//, 'vite']
  }
})
