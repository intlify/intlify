import intlify from 'intlify/vite'
import { defineConfig } from 'vite-plus'
import { playwright } from 'vite-plus/test/browser-playwright'

export default defineConfig({
  plugins: [intlify({ config: './intlify.config.json', profile: 'web-app', devUpdates: true })],
  test: {
    include: ['e2e/**/*.test.ts'],
    browser: {
      enabled: true,
      provider: playwright(),
      headless: true,
      // Each test file runs on the example's own page, which renders itself
      // through the plugin above, as it does for a visitor.
      testerHtmlPath: './index.html',
      instances: [{ browser: 'chromium' }]
    }
  }
})
