import { execFileSync } from 'node:child_process'
import { mkdir, mkdtemp, readFile, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'

import { expect, test } from 'vite-plus/test'

import {
  configTestInputs,
  detectChanges,
  listChangedPaths,
  lockChangesConfigTests,
  needsConfigTests,
  scriptsChangeConfigTests
} from './detect-changes.mjs'

const rootDir = fileURLToPath(new URL('..', import.meta.url))
// A file that the configuration tests read, and one that they do not.
const configSource = 'crates/intlify_config/src/lib.rs'
const guide = 'docs/guide.md'
const ignoreLog = () => {}

// Git in a scratch repository must not reach the repository that runs the tests.
const scratchGitEnv = Object.fromEntries(
  Object.entries(process.env).filter(([name]) => !name.startsWith('GIT_'))
)

test('compares from the merge base and lists both paths of a rename', async () => {
  await withScratchRepository(async repo => {
    await commit(repo, { [configSource]: 'pub fn a() {}\n', [guide]: '# Guide\n' })
    const base = git(repo, 'rev-parse', 'HEAD')

    git(repo, 'switch', '-q', '-c', 'docs')
    await commit(repo, { [guide]: '# Guide\n\nMore.\n' })
    const docs = git(repo, 'rev-parse', 'HEAD')

    // The base branch moves on, after the branch point, with a change that the
    // configuration tests read.
    git(repo, 'switch', '-q', 'main')
    await commit(repo, { [configSource]: 'pub fn a() { }\n' })
    const movedBase = git(repo, 'rev-parse', 'HEAD')

    expect(listChangedPaths(base, docs, repo)).toEqual([guide])
    expect(listChangedPaths(movedBase, docs, repo)).toEqual([guide])
    expect(detectChanges(movedBase, docs, repo, 'pull_request', ignoreLog)).toEqual({
      configTests: false
    })

    git(repo, 'switch', '-q', 'docs')
    git(repo, 'mv', configSource, 'docs/lib.rs')
    await commit(repo, {})
    const renamed = git(repo, 'rev-parse', 'HEAD')

    expect(listChangedPaths(docs, renamed, repo)).toEqual([configSource, 'docs/lib.rs'])
    expect(detectChanges(docs, renamed, repo, 'pull_request', ignoreLog)).toEqual({
      configTests: true
    })
  })
})

test('runs the configuration tests without a base commit that Git can compare', async () => {
  await withScratchRepository(async repo => {
    await commit(repo, { [guide]: '# Guide\n' })
    const head = git(repo, 'rev-parse', 'HEAD')

    for (const [base, reason] of [
      ['', 'There is no base commit to compare with, so the configuration tests run.'],
      ['0'.repeat(40), 'There is no base commit to compare with, so the configuration tests run.'],
      [
        'f'.repeat(40),
        `Git cannot compare ${'f'.repeat(40)}...${head}, so the configuration tests run.`
      ]
    ]) {
      const lines = []
      expect(
        detectChanges(base, head, repo, 'pull_request', line => lines.push(line)),
        base
      ).toEqual({ configTests: true })
      expect(lines[0], base).toBe(reason)
    }
  })
})

test('runs the configuration tests once a change touches their inputs', () => {
  for (const path of [
    'crates/intlify_config/src/lib.rs',
    'crates/intlify_config/conformance/suite-index-v0.json',
    'crates/intlify_config_memory_bench/Cargo.toml',
    'crates/intlify_locale_icu4x/data/manifest.json',
    'crates/intlify_measurement/src/lib.rs',
    'crates/intlify_shared_json/src/lib.rs',
    'tools/shared-json-vectors/scripts/verify-suite.mjs',
    'Cargo.toml',
    'rust-toolchain.toml',
    '.github/workflows/ci.yml',
    'scripts/detect-changes.mjs',
    'scripts/detect-changes.test.mjs',
    'scripts/lib/is-direct-run.mjs'
  ]) {
    expect(needsConfigTests(['crates/intlify_cli/src/main.rs', path]), path).toBe(true)
  }
})

test('skips the configuration tests when none of their inputs change', () => {
  for (const path of [
    guide,
    'crates/intlify_cli/src/main.rs',
    'crates/intlify_cli/Cargo.toml',
    'crates/intlify_authoring/src/lib.rs',
    'crates/intlify_configs/src/lib.rs',
    'crates/intlify_config',
    'packages/cli/package.json',
    'examples/web-vanilla-ts/src/app.ts',
    'pnpm-lock.yaml',
    'tools/mf-parser-bench/package.json',
    'scripts/release-npm.mjs',
    '.github/renovate.json'
  ]) {
    expect(needsConfigTests([path]), path).toBe(false)
  }
  expect(needsConfigTests([])).toBe(false)
})

test('counts a lock file change only when it reaches what the configuration tests build', async () => {
  const lock = lockText([
    ['intlify_config', '0.1.0', null, ['intlify_shared_json', 'serde']],
    ['intlify_config_memory_bench', '0.1.0', null, ['intlify_config']],
    ['intlify_shared_json', '0.1.0', null, ['serde']],
    ['intlify_cli', '0.1.0', null, ['intlify_config', 'cap-std']],
    ['serde', '1.0.0', 'aa', []],
    ['cap-std', '4.0.3', 'bb', []]
  ])
  expect(lockChangesConfigTests(lock, lock)).toBe(false)

  // A crate and a package that only other crates use.
  const added =
    lock +
    lockText([
      ['intlify_workflow', '0.1.0', null, ['intlify_cli', 'similar']],
      ['similar', '2.7.0', 'cc', []]
    ])
  expect(lockChangesConfigTests(lock, added)).toBe(false)
  expect(lockChangesConfigTests(lock, lock.replace('checksum = "bb"', 'checksum = "bd"'))).toBe(
    false
  )

  // What the configuration crates build from.
  expect(lockChangesConfigTests(lock, lock.replace('checksum = "aa"', 'checksum = "ab"'))).toBe(
    true
  )
  expect(lockChangesConfigTests(lock, lock.replace('version = "1.0.0"', 'version = "1.0.1"'))).toBe(
    true
  )
  const another = lock.replace(
    ' "serde",\n]\n\n[[package]]\nname = "intlify_config_memory_bench"',
    ' "serde",\n "cap-std",\n]\n\n[[package]]\nname = "intlify_config_memory_bench"'
  )
  expect(another).not.toBe(lock)
  expect(lockChangesConfigTests(lock, another)).toBe(true)

  // The repository's own lock file reads, and its packages divide as their users do.
  const committed = await readFile(join(rootDir, 'Cargo.lock'), 'utf8')
  expect(lockChangesConfigTests(committed, committed)).toBe(false)
  expect(lockChangesConfigTests(committed, withChecksumOf(committed, 'serde_json'))).toBe(true)
  expect(lockChangesConfigTests(committed, withChecksumOf(committed, 'file-id'))).toBe(false)
})

test('counts a package.json change only when it changes a script that runs the configuration tests', () => {
  const manifest = scripts =>
    JSON.stringify({ name: 'root', scripts, devDependencies: { 'vite-plus': '1.0.0' } })
  const scripts = {
    test: 'vp run test:except-config && vp run test:config',
    'test:except-config': 'cargo test -p intlify_cli',
    'test:config': 'cargo test -p intlify_config --all-targets',
    'conformance:check': 'vp run shared-json-vectors#check:suite'
  }
  const before = manifest(scripts)
  expect(scriptsChangeConfigTests(before, before)).toBe(false)

  for (const [label, after] of [
    [
      'another crate in the tests',
      { ...scripts, 'test:except-config': 'cargo test -p intlify_cli -p intlify_workflow' }
    ],
    ['a new script', { ...scripts, 'test:e2e': 'vp run web-vanilla-ts#test:e2e' }],
    ['the composed test script', { ...scripts, test: 'vp run test:except-config' }]
  ]) {
    expect(scriptsChangeConfigTests(before, manifest(after)), label).toBe(false)
  }
  expect(
    scriptsChangeConfigTests(before, before.replace('"vite-plus":"1.0.0"', '"vite-plus":"1.1.0"'))
  ).toBe(false)

  for (const [label, after] of [
    [
      'a changed configuration script',
      { ...scripts, 'test:config': 'cargo test -p intlify_config' }
    ],
    ['a removed configuration script', { ...scripts, 'conformance:check': undefined }],
    [
      'a new configuration script',
      { ...scripts, 'bench:config:smoke': 'cargo bench -p intlify_config_memory_bench' }
    ]
  ]) {
    expect(scriptsChangeConfigTests(before, manifest(after)), label).toBe(true)
  }
})

test('treats a lock file or package.json it cannot read as changed', () => {
  for (const [before, after] of [
    [null, '[[package]]\nname = "a"\nversion = "1"\n'],
    ['[[package]]\nname = "a"\nversion = "1"\n', null],
    ['not a lock file', 'not a lock file'],
    [
      '[[package]]\nname = "intlify_config"\nversion = "1"\ndependencies = [\n "serde",\n]\n',
      '[[package]]\nname = "intlify_config"\nversion = "1"\ndependencies = [\n "serde",\n]\n'
    ]
  ]) {
    expect(lockChangesConfigTests(before, after)).toBe(true)
  }
  for (const [before, after] of [
    [null, '{}'],
    ['{}', null],
    ['{', '{'],
    ['{"scripts":[]}', '{"scripts":[]}']
  ]) {
    expect(scriptsChangeConfigTests(before, after)).toBe(true)
  }
  expect(needsConfigTests(['Cargo.lock'])).toBe(true)
  expect(needsConfigTests(['package.json'])).toBe(true)
})

test('lists every workspace crate that the configuration tests build', async () => {
  const crates = new Set()
  const pending = ['intlify_config', 'intlify_config_memory_bench']
  while (pending.length > 0) {
    const name = pending.pop()
    if (crates.has(name)) {
      continue
    }
    crates.add(name)
    const manifest = await readFile(join(rootDir, 'crates', name, 'Cargo.toml'), 'utf8')
    for (const match of manifest.matchAll(/\bpath\s*=\s*"\.\.\/(?<name>[\w-]+)"/g)) {
      pending.push(match.groups.name)
    }
  }

  const listed = configTestInputs
    .filter(input => input.startsWith('crates/'))
    .map(input => input.slice('crates/'.length, -1))
  const byName = (a, b) => a.localeCompare(b)
  expect(listed.toSorted(byName)).toEqual([...crates].toSorted(byName))
})

test('runs the configuration tests on every push and skips them for an unrelated pull request', async () => {
  await withScratchRepository(async repo => {
    await commit(repo, {
      'crates/intlify_cli/src/main.rs': 'fn main() {}\n',
      'crates/intlify_config/src/lib.rs': 'pub fn a() {}\n'
    })
    const base = git(repo, 'rev-parse', 'HEAD')

    git(repo, 'switch', '-q', '-c', 'cli')
    await commit(repo, { 'crates/intlify_cli/src/main.rs': 'fn main() { }\n' })
    const cli = git(repo, 'rev-parse', 'HEAD')
    await commit(repo, { 'crates/intlify_config/src/lib.rs': 'pub fn a() { }\n' })
    const config = git(repo, 'rev-parse', 'HEAD')

    const skipped = { configTests: false }
    const run = { configTests: true }
    expect(detectChanges(base, cli, repo, 'pull_request', ignoreLog)).toEqual(skipped)
    expect(detectChanges(base, config, repo, 'pull_request', ignoreLog)).toEqual(run)
    expect(detectChanges(base, cli, repo, 'push', ignoreLog)).toEqual(run)
    expect(detectChanges(base, cli, repo, '', ignoreLog)).toEqual(run)

    const lines = []
    detectChanges(base, cli, repo, 'pull_request', line => lines.push(line))
    expect(lines.at(-1)).toBe(
      'The configuration tests are skipped, since none of their inputs change.'
    )
  })
})

test('reads the lock file and package.json at the merge base and the head', async () => {
  const lock = lockText([
    ['intlify_config', '0.1.0', null, ['serde']],
    ['intlify_config_memory_bench', '0.1.0', null, ['intlify_config']],
    ['serde', '1.0.0', 'aa', []]
  ])
  const manifest = scripts => `${JSON.stringify({ scripts }, null, 2)}\n`
  const scripts = { 'test:config': 'cargo test -p intlify_config' }
  await withScratchRepository(async repo => {
    await commit(repo, { 'Cargo.lock': lock, 'package.json': manifest(scripts) })
    const base = git(repo, 'rev-parse', 'HEAD')

    git(repo, 'switch', '-q', '-c', 'crate')
    await commit(repo, {
      'crates/intlify_workflow/src/lib.rs': 'pub fn run() {}\n',
      'Cargo.lock': lock + lockText([['intlify_workflow', '0.1.0', null, []]]),
      'package.json': manifest({ ...scripts, 'test:workflow': 'cargo test -p intlify_workflow' })
    })
    const crate = git(repo, 'rev-parse', 'HEAD')
    await commit(repo, { 'Cargo.lock': lock.replace('checksum = "aa"', 'checksum = "ab"') })
    const bumped = git(repo, 'rev-parse', 'HEAD')

    expect(detectChanges(base, crate, repo, 'pull_request', ignoreLog).configTests).toBe(false)
    expect(detectChanges(base, bumped, repo, 'pull_request', ignoreLog).configTests).toBe(true)
  })
})

// Write Cargo lock tables for `[name, version, checksum, dependencies]` rows.
function lockText(rows) {
  return rows
    .map(([name, version, checksum, dependencies]) =>
      [
        '[[package]]',
        `name = "${name}"`,
        `version = "${version}"`,
        ...(checksum === null
          ? []
          : [
              'source = "registry+https://github.com/rust-lang/crates.io-index"',
              `checksum = "${checksum}"`
            ]),
        ...(dependencies.length === 0
          ? []
          : ['dependencies = [', ...dependencies.map(dependency => ` "${dependency}",`), ']']),
        ''
      ].join('\n')
    )
    .join('\n')
}

// Change the first digit of one registry package's checksum.
function withChecksumOf(lock, name) {
  const changed = lock.replace(
    new RegExp(
      `(name = "${name}"\\nversion = "[^"]*"\\nsource = "[^"]*"\\nchecksum = ")([0-9a-f])`
    ),
    (_, prefix, digit) => prefix + (digit === '0' ? '1' : '0')
  )
  expect(changed, name).not.toBe(lock)
  return changed
}

async function withScratchRepository(run) {
  const repo = await mkdtemp(join(tmpdir(), 'intlify-detect-changes-'))
  try {
    git(repo, 'init', '-q', '-b', 'main')
    await run(repo)
  } finally {
    await rm(repo, { recursive: true, force: true })
  }
}

async function commit(repo, files) {
  for (const [path, content] of Object.entries(files)) {
    await mkdir(dirname(join(repo, path)), { recursive: true })
    await writeFile(join(repo, path), content)
  }
  git(repo, 'add', '-A')
  git(
    repo,
    '-c',
    'user.name=Intlify CI',
    '-c',
    'user.email=ci@example.invalid',
    '-c',
    'commit.gpgsign=false',
    'commit',
    '-q',
    '--no-verify',
    '-m',
    'change'
  )
}

function git(cwd, ...args) {
  return execFileSync('git', args, { cwd, encoding: 'utf8', env: scratchGitEnv }).trim()
}
