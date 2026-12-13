import { spawnSync } from 'node:child_process'

/**
 * Run a command with the parent's standard streams and fail unless it exits
 * with status zero.
 *
 * @param commandName - The command.
 * @param commandArgs - Its arguments.
 * @param options - More `spawnSync` options, such as `cwd` or `env`.
 * @throws {Error} When the command does not exit with status zero.
 */
export function run(commandName, commandArgs, options) {
  const result = spawnSync(commandName, commandArgs, {
    ...options,
    stdio: 'inherit',
    shell: process.platform === 'win32'
  })
  if (result.status !== 0) {
    throw new Error(`${commandName} ${commandArgs.join(' ')} failed`)
  }
}
