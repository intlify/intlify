import { execFileSync } from 'node:child_process'
import { appendFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'

import { isDirectRun } from './lib/is-direct-run.mjs'

const defaultRootDir = fileURLToPath(new URL('..', import.meta.url))

/**
 * Design documents that tests read: none, since the code follows the design
 * documents without reading them.
 *
 * A change to one of them could fail a test, so it would run every CI job, as a
 * change to code does. `docs-only-change.test.mjs` checks this set against the
 * design documents that code names by path.
 */
export const testedDesignDocuments = new Set([])

/**
 * Paths that the configuration tests read or run on.
 *
 * The configuration tests are `intlify_config`'s tests, the checks of its
 * committed artifacts, and its benchmark smoke, the slowest steps of CI. A
 * path that ends in `/` stands for every file under that directory. The list
 * holds the crate, the workspace crates it builds from, its memory benchmark,
 * the Node tool that checks its committed artifacts, the workspace manifest,
 * lock file, and toolchain, and what decides how CI runs the tests: the
 * workflows, the root `package.json` scripts, and this check's own files.
 * `docs-only-change.test.mjs` checks the crates against their manifests.
 */
export const configTestInputs = [
  'crates/intlify_config/',
  'crates/intlify_config_memory_bench/',
  'crates/intlify_locale_icu4x/',
  'crates/intlify_measurement/',
  'crates/intlify_shared_json/',
  'tools/shared-json-vectors/',
  'Cargo.toml',
  'Cargo.lock',
  'rust-toolchain.toml',
  'package.json',
  '.github/workflows/',
  'scripts/detect-docs-only-change.mjs',
  'scripts/docs-only-change.test.mjs',
  'scripts/lib/is-direct-run.mjs'
]

/**
 * Check whether a change touches design documents alone.
 *
 * A design document is a Markdown file under `design/` or a file under
 * `design/assets/`, such as a figure. A change to design documents alone needs
 * the formatting check and none of the builds or tests. An empty change is not
 * one.
 *
 * @param paths - Repository-relative paths that the change adds, modifies, or deletes.
 * @returns Whether every path is a design document that no test reads.
 */
export function isDocsOnlyChange(paths) {
  return paths.length > 0 && paths.every(isUntestedDesignDocument)
}

/**
 * Check whether a change touches what the configuration tests read or run on.
 *
 * @param paths - Repository-relative paths that the change adds, modifies, or deletes.
 * @returns Whether some path is one of {@link configTestInputs}.
 */
export function needsConfigTests(paths) {
  return paths.some(isConfigTestInput)
}

/**
 * List the paths that a change adds, modifies, or deletes.
 *
 * The change runs from the merge base of the two commits to the head commit,
 * the comparison GitHub's path filters make for a pull request. A rename lists
 * both of its paths, so moving code under `design/` still changes code.
 *
 * @param base - Commit the change starts from.
 * @param head - Commit the change ends at.
 * @param cwd - Directory of the repository.
 * @returns Repository-relative paths, in Git's order.
 */
export function listChangedPaths(base, head, cwd) {
  const output = execFileSync(
    'git',
    ['diff', '--name-only', '--no-renames', '-z', `${base}...${head}`, '--'],
    { cwd, encoding: 'utf8', stdio: ['ignore', 'pipe', 'pipe'] }
  )
  return output.split('\0').filter(path => path !== '')
}

/**
 * Decide what CI runs for a change.
 *
 * Any doubt runs everything: no base commit (a manual run, or a push that
 * creates a branch), or two commits that Git cannot compare. Only a pull
 * request may skip the configuration tests; every push runs them.
 *
 * @param base - Commit the change starts from; empty or all zeros when there is none.
 * @param head - Commit the change ends at.
 * @param cwd - Directory of the repository.
 * @param event - Name of the event that started the run, such as `pull_request` or `push`.
 * @param log - Receives each line that explains the decisions.
 * @returns `docsOnly`, whether the change touches design documents that no test reads and nothing else, and `configTests`, whether the configuration tests run.
 */
export function detectChanges(base, head, cwd, event, log = console.log) {
  if (!isCommitId(base)) {
    log('There is no base commit to compare with, so every job runs.')
    return { docsOnly: false, configTests: true }
  }

  let paths
  try {
    paths = listChangedPaths(base, head, cwd)
  } catch (error) {
    log(`Git cannot compare ${base}...${head}, so every job runs.`)
    log(String(error?.message ?? error))
    return { docsOnly: false, configTests: true }
  }

  log(`${base}...${head} changes ${paths.length} path(s):`)
  for (const path of paths) {
    log(`  ${path}`)
  }
  const docsOnly = isDocsOnlyChange(paths)
  const pullRequest = event === 'pull_request'
  const configTests = !pullRequest || needsConfigTests(paths)
  if (docsOnly) {
    log('Only design documents change, so the design document lint runs alone.')
  } else if (!pullRequest) {
    log('Every job runs, with the configuration tests, as on every push.')
  } else if (configTests) {
    log('Every job runs, with the configuration tests, since the change touches their inputs.')
  } else {
    log('Every job runs, without the configuration tests, since none of their inputs change.')
  }
  return { docsOnly, configTests }
}

if (isDirectRun(import.meta.url)) {
  const { docsOnly, configTests } = detectChanges(
    process.env.BASE_SHA ?? '',
    process.env.HEAD_SHA ?? '',
    defaultRootDir,
    process.env.EVENT_NAME ?? ''
  )
  const output = `docs_only=${docsOnly}\nconfig_tests=${configTests}\n`
  if (process.env.GITHUB_OUTPUT) {
    appendFileSync(process.env.GITHUB_OUTPUT, output)
  } else {
    process.stdout.write(output)
  }
}

function isUntestedDesignDocument(path) {
  return isDesignDocument(path) && !testedDesignDocuments.has(path)
}

function isDesignDocument(path) {
  return path.startsWith('design/assets/') || (path.startsWith('design/') && path.endsWith('.md'))
}

function isConfigTestInput(path) {
  return configTestInputs.some(input =>
    input.endsWith('/') ? path.startsWith(input) : path === input
  )
}

function isCommitId(value) {
  return /^[0-9a-f]{40}$/.test(value) && !/^0+$/.test(value)
}
