import intlify from 'intlify/vite'
import { defineConfig } from 'vite-plus'

export default defineConfig({
  plugins: [intlify({ config: './intlify.config.json', profile: 'web-app' })]
})
