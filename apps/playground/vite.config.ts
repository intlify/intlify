import vue from '@vitejs/plugin-vue'
import { createRequire } from 'node:module'
import { defineConfig } from 'vite-plus'
import { voidPlugin } from 'void'

import { oxMf2WasmAssets } from './vite/oxMf2WasmAssets.ts'

const require = createRequire(import.meta.url)
const oxMf2WasmPackage = require('@intlify/ox-mf2-wasm/package.json') as {
  version: string
}

export default defineConfig({
  define: {
    __OX_MF2_WASM_VERSION__: JSON.stringify(oxMf2WasmPackage.version)
  },
  optimizeDeps: {
    exclude: ['@intlify/ox-mf2-wasm']
  },
  build: {
    chunkSizeWarningLimit: 4000
  },
  plugins: [oxMf2WasmAssets(), voidPlugin(), vue()]
})
