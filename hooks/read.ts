import type { EngineInterface } from 'claude-code'

import type { BotList, Readiness } from '../types'

import { prOf } from './pr'
import type { Read } from './view'

// How old a readiness may be that `rlp watch` or an earlier `rlp ready`
// read, so the band does not ask GitHub what a running watch already asks.
export const MAX_AGE_S = 120

export async function rlp($: EngineInterface, argv: string[]) {
  return $.process.run(['rlp', ...argv], { timeoutMs: 60_000 })
}

// The line of stderr that says what went wrong: the one rlp or its argument
// parser marks as the error, or else the last one.
export function failure(stderr: string, fallback: string): string {
  const lines = stderr.split('\n').map(l => l.trim()).filter(l => l !== '')
  const marked = lines.find(l => /^(?:error|rlp):/i.test(l))

  return marked ?? lines.at(-1) ?? fallback
}

type Ran = { exitCode: number; stdout: string; stderr: string }

async function run($: EngineInterface, argv: string[]): Promise<Ran> {
  return rlp($, argv).catch((error: unknown) => ({
    exitCode: 127,
    stdout: '',
    stderr: error instanceof Error ? error.message : String(error),
  }))
}

// What rlp printed as JSON, if it ran with one of the exit codes `ok`.
function parsed<T>(ran: Ran, ok: number[]): { value: T | null; error: string | null } {
  const error = failure(ran.stderr, `rlp exited with ${ran.exitCode}`)
  if (!ok.includes(ran.exitCode)) return { value: null, error }
  try {
    return { value: JSON.parse(ran.stdout) as T, error: null }
  } catch {
    return { value: null, error }
  }
}

// The pull request of the checkout, as gh finds it for its branch.
export async function checkoutPr($: EngineInterface): Promise<string | null> {
  const found = await $.process
    .run(['gh', 'pr', 'view', '--json', 'url', '--jq', '.url'])
    .catch(() => null)

  return found && found.exitCode === 0 ? prOf(found.stdout) : null
}

// The repositories of the checkout's remotes, lowercased owner/repo, as
// `git remote -v` names them; null when git can't tell.
export async function checkoutRepos($: EngineInterface): Promise<string[] | null> {
  const found = await $.process.run(['git', 'remote', '-v']).catch(() => null)
  if (!found || found.exitCode !== 0) return null

  return found.stdout
    .split('\n')
    .map(l => l.split(/\s+/)[1] ?? '')
    .map(url => /[/:]([^/:]+)\/([^/]+?)(?:\.git)?\/?$/.exec(url))
    .filter(m => m !== null)
    .map(m => `${m[1]}/${m[2]}`.toLowerCase())
}

// Where a switch of a bot is written: `--local` while no pull request is
// shown, when a local choice exists, or when a remote of the checkout is the
// pull request's repository, as rlp counts the local file then; `--global`
// for a pull request of another repository; null while git can't tell the
// remotes, so no configuration of unknown reach is written.
export async function switchScope(
  $: EngineInterface,
  pr: string | null,
  source: string,
): Promise<'--local' | '--global' | null> {
  if (source === 'local') return '--local'
  const repos = await checkoutRepos($)
  if (repos === null) return null
  const same = pr === null || repos.includes(pr.split('#')[0]?.toLowerCase() ?? '')

  return same ? '--local' : '--global'
}

// The bots rlp lists, for a pull request or none: without one, rlp reads
// only the configuration; with one, how each reviewed, from what any rlp
// command read of it at most MAX_AGE_S ago, and from GitHub the rest.
export async function readBots(
  $: EngineInterface,
  pr: string | null,
): Promise<{ list: BotList | null; error: string | null }> {
  const argv = pr === null ? ['--json', 'bots'] : ['--json', 'bots', pr, '--max-age', String(MAX_AGE_S)]
  const { value, error } = parsed<BotList>(await run($, argv), [0])

  return { list: value, error }
}

// Whether the pull request is ready, as rlp ready tells: it exits with 1
// when it is not, and prints it all the same. rlp works it out from what
// any rlp command read at most MAX_AGE_S ago, and from GitHub the rest, so
// a switch of the bots shows at once without asking GitHub.
async function readReady(
  $: EngineInterface,
  pr: string,
): Promise<{ value: Readiness | null; error: string | null }> {
  const argv = ['--json', 'ready', pr, '--max-age', String(MAX_AGE_S)]

  return parsed<Readiness>(await run($, argv), [0, 1])
}

/** What a refresh reads, besides the readiness: the bots too. */
export type Want = { bots: boolean }

export async function readPr($: EngineInterface, pr: string, want: Want): Promise<Read> {
  // One after the other: the bots then come from what the readiness just
  // read, without asking GitHub a second time.
  const ready = await readReady($, pr)
  const bots = want.bots ? await readBots($, pr) : null

  return {
    pr,
    closed: ready.value?.closed === true,
    ready: ready.value,
    error: ready.error,
    bots,
  }
}
