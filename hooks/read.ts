import type { EngineInterface } from 'claude-code'

import type { BotList, Entry, Readiness } from '../types'

import { prOf } from './pr'
import type { Read } from './view'

export async function rlp($: EngineInterface, argv: string[]) {
  return $.process.run(['rlp', ...argv], { timeoutMs: 60_000 })
}

export function failure(stderr: string, fallback: string): string {
  const line = stderr.trim().split('\n').pop()

  return line ? line : fallback
}

// The pull request of the checkout, as gh finds it for its branch.
export async function checkoutPr($: EngineInterface): Promise<string | null> {
  const found = await $.process
    .run(['gh', 'pr', 'view', '--json', 'url', '--jq', '.url'])
    .catch(() => null)

  return found && found.exitCode === 0 ? prOf(found.stdout) : null
}

// The bots rlp lists, for a pull request or none.
export async function readBots($: EngineInterface, pr: string | null): Promise<Entry> {
  const argv = pr === null ? ['--json', 'bots'] : ['--json', 'bots', pr]
  const ran = await rlp($, argv).catch((error: unknown) => ({
    exitCode: 127,
    stdout: '',
    stderr: String(error),
  }))
  if (ran.exitCode === 0) {
    return { list: JSON.parse(ran.stdout) as BotList, ready: null, error: null }
  }

  return { list: null, ready: null, error: failure(ran.stderr, `rlp exited with ${ran.exitCode}`) }
}

// Whether the pull request is ready, as rlp ready tells: it exits with 1
// when it is not, and prints it all the same.
async function readReady($: EngineInterface, pr: string): Promise<Readiness | null> {
  const ran = await rlp($, ['--json', 'ready', pr]).catch(() => null)
  if (ran === null || (ran.exitCode !== 0 && ran.exitCode !== 1)) return null
  try {
    return JSON.parse(ran.stdout) as Readiness
  } catch {
    return null
  }
}

export async function readPr($: EngineInterface, pr: string): Promise<Read> {
  const [entry, ready] = await Promise.all([readBots($, pr), readReady($, pr)])

  return { pr, closed: ready?.closed === true, entry: { ...entry, ready } }
}
