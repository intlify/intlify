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
 * Paths that the configuration tests read or run on as a whole.
 *
 * The configuration tests are `intlify_config`'s tests, the checks of its
 * committed artifacts, and its benchmark smoke, the slowest steps of CI. A
 * path that ends in `/` stands for every file under that directory. The list
 * holds the crate, the workspace crates it builds from, its memory benchmark,
 * the Node tool that checks its committed artifacts, the workspace manifest
 * and toolchain, and what decides how CI runs the tests: the workflows and
 * this check's own files. `docs-only-change.test.mjs` checks the crates
 * against their manifests.
 */
export const configTestInputs = [
  'crates/intlify_config/',
  'crates/intlify_config_memory_bench/',
  'crates/intlify_dev_support/',
  'crates/intlify_locale_icu4x/',
  'crates/intlify_measurement/',
  'crates/intlify_shared_json/',
  'tools/shared-json-vectors/',
  'Cargo.toml',
  'rust-toolchain.toml',
  '.github/workflows/',
  'scripts/detect-docs-only-change.mjs',
  'scripts/docs-only-change.test.mjs',
  'scripts/lib/is-direct-run.mjs'
]

/**
 * Files that the configuration tests use only in part, each with the check
 * that decides whether a change reaches that part.
 *
 * A pull request that adds a crate or a script changes both files, so a
 * change to either runs the tests only when it changes what they build or
 * run.
 */
export const configTestParts = {
  'Cargo.lock': lockChangesConfigTests,
  'package.json': scriptsChangeConfigTests
}

/** The workspace crates the configuration tests build. */
const configCrates = ['intlify_config', 'intlify_config_memory_bench']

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
 * @param read - Gives a changed file's text before and after the change, each `null` when absent or unreadable. Without it, every file of {@link configTestParts} counts as changed.
 * @returns Whether some path is one of {@link configTestInputs}, or a file of {@link configTestParts} whose relevant part changes.
 */
export function needsConfigTests(paths, read = () => ({ before: null, after: null })) {
  return paths.some(path => {
    if (isConfigTestInput(path)) {
      return true
    }
    const changes = Object.hasOwn(configTestParts, path) ? configTestParts[path] : undefined
    if (changes === undefined) {
      return false
    }
    const { before, after } = read(path)
    return changes(before, after)
  })
}

/**
 * Check whether a lock file change reaches what the configuration tests build.
 *
 * It compares the locked packages that the configuration crates reach through
 * their dependencies, each with its version, source, checksum, and own
 * dependencies. A package that only other crates use is outside that set, so
 * adding a crate or a dependency elsewhere does not change it.
 *
 * @param before - Lock file text before the change, or `null` when absent.
 * @param after - Lock file text after the change, or `null` when absent.
 * @returns Whether the set differs, or either side cannot be read.
 */
export function lockChangesConfigTests(before, after) {
  const [was, is] = [lockedConfigClosure(before), lockedConfigClosure(after)]
  return was === null || is === null || was !== is
}

/**
 * Check whether a `package.json` change reaches the scripts that run the
 * configuration tests.
 *
 * A script runs them when its command names a configuration crate or the
 * Node tool that checks their artifacts. Other scripts, dependencies, and
 * fields are outside the tests.
 *
 * @param before - File text before the change, or `null` when absent.
 * @param after - File text after the change, or `null` when absent.
 * @returns Whether such a script is added, removed, or changed, or either side cannot be read.
 */
export function scriptsChangeConfigTests(before, after) {
  const [was, is] = [scriptsOf(before), scriptsOf(after)]
  if (was === null || is === null) {
    return true
  }
  const names = new Set([...Object.keys(was), ...Object.keys(is)])
  return [...names].some(
    name => was[name] !== is[name] && [was[name], is[name]].some(runsConfigTests)
  )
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
  const configTests = !pullRequest || needsConfigTests(paths, contentReader(base, head, cwd))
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

// Read a file at the merge base of the two commits and at the head commit, as
// the change compares them.
function contentReader(base, head, cwd) {
  let mergeBase
  return path => {
    mergeBase ??= gitOutput(['merge-base', base, head], cwd)?.trim() ?? null
    return {
      before: mergeBase === null ? null : gitOutput(['show', `${mergeBase}:${path}`], cwd),
      after: gitOutput(['show', `${head}:${path}`], cwd)
    }
  }
}

function gitOutput(args, cwd) {
  try {
    return execFileSync('git', args, {
      cwd,
      encoding: 'utf8',
      stdio: ['ignore', 'pipe', 'pipe'],
      maxBuffer: 64 * 1024 * 1024
    })
  } catch {
    return null
  }
}

// Describe the locked packages that the configuration crates reach, one line
// per package in a fixed order, or return `null` when the text is absent, is
// not a lock file this check reads, or names a dependency it cannot resolve.
function lockedConfigClosure(text) {
  const packages = text === null ? null : lockedPackages(text)
  if (packages === null) {
    return null
  }
  const reached = new Map()
  const pending = configCrates.map(name => resolveLocked(packages, name))
  while (pending.length > 0) {
    const locked = pending.pop()
    if (locked === null) {
      return null
    }
    const key = `${locked.name} ${locked.version}`
    if (reached.has(key)) {
      continue
    }
    reached.set(key, JSON.stringify(locked))
    pending.push(...locked.dependencies.map(dependency => resolveLocked(packages, dependency)))
  }
  return [...reached.keys()]
    .toSorted((a, b) => a.localeCompare(b))
    .map(key => reached.get(key))
    .join('\n')
}

// Read the `[[package]]` tables of a Cargo lock file.
function lockedPackages(text) {
  const packages = []
  let current = null
  let dependencies = false
  for (const line of text.split(/\r?\n/)) {
    if (dependencies) {
      if (line === ']') {
        dependencies = false
        continue
      }
      const dependency = /^ "([^"]+)",$/.exec(line)
      if (dependency === null) {
        return null
      }
      current.dependencies.push(dependency[1])
    } else if (line === '[[package]]') {
      current = { name: null, version: null, source: null, checksum: null, dependencies: [] }
      packages.push(current)
    } else if (line.startsWith('[')) {
      current = null
    } else if (current !== null && line === 'dependencies = [') {
      dependencies = true
    } else if (current !== null) {
      const field = /^(name|version|source|checksum) = "([^"]*)"$/.exec(line)
      if (field !== null) {
        current[field[1]] = field[2]
      }
    }
  }
  return packages.every(locked => locked.name !== null && locked.version !== null) ? packages : null
}

// Find the one locked package a dependency entry (`name`, `name version`, or
// `name version (source)`) names.
function resolveLocked(packages, dependency) {
  const [name, version] = dependency.split(' ')
  const matches = packages.filter(
    locked => locked.name === name && (version === undefined || locked.version === version)
  )
  return matches.length === 1 ? matches[0] : null
}

function scriptsOf(text) {
  if (text === null) {
    return null
  }
  try {
    const scripts = JSON.parse(text).scripts ?? {}
    return typeof scripts === 'object' && !Array.isArray(scripts) ? scripts : null
  } catch {
    return null
  }
}

function runsConfigTests(command) {
  return (
    typeof command === 'string' &&
    (configCrates.some(crate => command.includes(crate)) || command.includes('shared-json-vectors'))
  )
}

function isCommitId(value) {
  return /^[0-9a-f]{40}$/.test(value) && !/^0+$/.test(value)
}
