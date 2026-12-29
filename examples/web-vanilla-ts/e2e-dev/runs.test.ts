import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'

import intlify from 'intlify/vite'
import { afterEach, beforeEach, describe, expect, test, vi } from 'vite-plus/test'
import { startVitest } from 'vite-plus/test/node'
import type { Vitest } from 'vite-plus/test/node'

// Vitest runs a test of the example's page, and keeps the modules it
// transformed for the run after it.

const root = fileURLToPath(new URL('..', import.meta.url))
const unit = join(root, 'src/activity.ts')
const config = join(root, 'intlify.config.json')
const written = [unit, config].map(file => [file, readFileSync(file, 'utf8')] as const)

// The directory that keeps what a run transformed.
let kept = ''

beforeEach(() => {
  kept = mkdtempSync(join(tmpdir(), 'intlify-runs-'))
})

afterEach(() => {
  for (const [file, text] of written) {
    writeFileSync(file, text)
  }
  rmSync(kept, { recursive: true, force: true })
})

/**
 * Run the test of the page.
 *
 * @param watch - Whether it goes on, to run the test again.
 * @returns The run.
 */
function started(watch: boolean): Promise<Vitest> {
  return startVitest(
    'test',
    [],
    {
      root,
      config: false,
      watch,
      include: ['e2e-dev/runs/*.ts'],
      reporters: [{}],
      fsModuleCache: true,
      fsModuleCachePath: kept
    },
    {
      plugins: [intlify({ profile: 'web-app' })],
      server: { watch: { usePolling: true, interval: 50 } }
    }
  )
}

/**
 * What failed as a run of the test ran it last, or kept it from running.
 *
 * @param vitest - The run.
 * @returns What each failure says.
 */
function failures(vitest: Vitest): string[] {
  const modules = vitest.state.getTestModules()
  expect(modules).toHaveLength(1)
  return modules.flatMap(module => {
    const tests = [...module.children.allTests()]
    // A module that cannot be read has none, and says why itself.
    const errors = [...module.errors(), ...tests.flatMap(ran => ran.result().errors ?? [])]
    expect(tests.length + errors.length).toBeGreaterThan(0)
    return errors.map(({ message }) => message)
  })
}

/**
 * Run the test of the page once.
 *
 * @returns What each failure says.
 */
async function run(): Promise<string[]> {
  const vitest = await started(false)
  try {
    return failures(vitest)
  } finally {
    await vitest.close()
  }
}

describe('a test run after another', () => {
  test('shows the text of each message, though another unit changed since', async () => {
    expect(await run()).toEqual([])
    // The messages of the project are numbered anew.
    writeFileSync(unit, 'export {}\n')
    expect(await run()).toEqual([])
  })
})

describe('a run of tests that goes on', () => {
  test('localizes a script that the patterns no longer exclude', async () => {
    const read = JSON.parse(readFileSync(config, 'utf8'))
    read.profiles['web-app'].sources = { exclude: ['src/app.ts'] }
    writeFileSync(config, JSON.stringify(read))
    const vitest = await started(true)
    try {
      expect(failures(vitest)).toEqual([expect.stringContaining('intent()')])
      writeFileSync(...written[1])
      const again = async () => {
        const [module] = vitest.state.getTestModules()
        await vitest.rerunTestSpecifications([module.toTestSpecification()])
        expect(failures(vitest)).toEqual([])
      }
      await vi.waitFor(again, { timeout: 20_000, interval: 200 })
    } finally {
      await vitest.close()
    }
  })
})
