import { defineConfig } from 'vite-plus'
import { playwright } from 'vite-plus/test/browser-playwright'

// The binding assembles DOM nodes, which only a browser has: these tests run
// in Vitest's browser mode, apart from the package's Node tests.
export default defineConfig({
  test: {
    include: ['tests/dom/**/*.test.ts'],
    browser: {
      enabled: true,
      provider: playwright(),
      headless: true,
      // A failure's assertion says what went wrong; no screenshot is kept.
      screenshotFailures: false,
      instances: [{ browser: 'chromium' }]
    }
  }
})
