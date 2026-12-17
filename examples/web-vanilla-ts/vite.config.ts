import intlify from 'intlify/vite'
import { defineConfig } from 'vite-plus'
import { playwright } from 'vite-plus/test/browser-playwright'

import { servedBuild } from './e2e/built'

export default defineConfig({
  plugins: [
    intlify({ config: './intlify.config.json', profile: 'web-app', devUpdates: true }),
    servedBuild()
  ],
  test: {
    include: ['e2e/**/*.test.ts'],
    // The production build that e2e/loading.test.ts opens, made once first.
    globalSetup: ['./e2e/setup.ts'],
    browser: {
      enabled: true,
      provider: playwright(),
      headless: true,
      // Each test file runs on the example's own page, which renders itself
      // through the intlify plugin above, as it does for a visitor.
      testerHtmlPath: './index.html',
      instances: [{ browser: 'chromium' }]
    }
  }
})
