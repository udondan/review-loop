import type { EngineInterface } from 'claude-code'

import type { BotList, Readiness, Report } from '../types'

import { prOf } from './pr'
import type { Findings, Read } from './view'

// How old a readiness may be that `rlp watch` or an earlier `rlp ready`
// read, so the band does not ask GitHub what a running watch already asks.
export const MAX_AGE_S = 120

// How old what rlp keeps of an ended pull request may be for the pane, a day:
// little comes after the end, such as the result of a check still running.
export const ENDED_AGE_S = 86_400

// The age, ten years, that takes whatever rlp keeps: it asks GitHub only for
// what no command read yet, or what one dropped because it changed it.
export const ANY_AGE_S = 315_360_000

// When GitHub answers again, in ms, if `error` of rlp tells of a rate limit.
export function limitOf(error: string | null): number | null {
  const time = Date.parse(/the limit resets at (\S+)/.exec(error ?? '')?.[1] ?? '')

  return Number.isNaN(time) ? null : time
}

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

// `unstarted`: rlp did not start at all, for example because the directory
// of the session was just removed, as with a worktree after its merge. A
// call that started and ran out of time is no such case: its error shows.
type Ran = { exitCode: number; stdout: string; stderr: string; unstarted?: boolean }

async function run($: EngineInterface, argv: string[]): Promise<Ran> {
  return rlp($, argv).catch((error: unknown) => {
    const message = error instanceof Error ? error.message : String(error)

    return { exitCode: 127, stdout: '', stderr: message, unstarted: /ENOENT|no such file/i.test(message) }
  })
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

// Where a switch of a bot without a pull request is written: the file of
// the checkout, `--local`; null while git can't tell the remotes, so no
// configuration of unknown reach is written.
export async function switchScope($: EngineInterface, source: string): Promise<'--local' | null> {
  if (source === 'local') return '--local'

  return (await checkoutRepos($)) === null ? null : '--local'
}

// The bots rlp lists, for a pull request or none: without one, rlp reads
// only the configuration; with one, how each reviewed, from what any rlp
// command read of it at most `maxAge` seconds ago, and from GitHub the rest.
export async function readBots(
  $: EngineInterface,
  pr: string | null,
  maxAge = MAX_AGE_S,
): Promise<{ list: BotList | null; error: string | null }> {
  const argv = pr === null ? ['--json', 'bots'] : ['--json', 'bots', pr, '--max-age', String(maxAge)]
  const { value, error } = parsed<BotList>(await run($, argv), [0])

  return { list: value, error }
}

// Whether the pull request is ready, as rlp ready tells: it exits with 1
// when it is not, and prints it all the same. rlp works it out from what
// any rlp command read at most `maxAge` seconds ago, and from GitHub the rest, so
// a switch of the bots shows at once without asking GitHub.
async function readReady(
  $: EngineInterface,
  pr: string,
  maxAge: number,
): Promise<{ value: Readiness | null; error: string | null; unstarted: boolean }> {
  const argv = ['--json', 'ready', pr, '--max-age', String(maxAge)]
  const ran = await run($, argv)

  return { ...parsed<Readiness>(ran, [0, 1]), unstarted: ran.unstarted === true }
}

// The findings of a pull request and how they were handled, from what any
// rlp command read of it at most `maxAge` seconds ago, and from GitHub the rest.
async function readReport($: EngineInterface, pr: string, maxAge: number): Promise<Findings> {
  const argv = ['--json', 'report', pr, '--max-age', String(maxAge)]
  const { value, error } = parsed<Report>(await run($, argv), [0])

  return { report: value, error }
}

// The version rlp tells, or null when it does not run.
export async function readVersion($: EngineInterface): Promise<string | null> {
  const ran = await run($, ['--version'])
  if (ran.exitCode !== 0) return null

  return ran.stdout.trim().split(/\s+/).at(-1) || null
}

/**
 * What a refresh reads, besides the readiness: for the open pane, the bots
 * and findings too; and how many seconds old what rlp keeps may be.
 */
export type Want = { pane: boolean; maxAge: number }

/** Takes what is known of a pull request once its readiness is read, before its bots and findings. */
export type Early = (read: Read) => Promise<unknown>

export async function readPr($: EngineInterface, pr: string, { pane, maxAge }: Want, early: Early): Promise<Read> {
  // One after the other: the bots and findings then come from what the
  // readiness just read, without asking GitHub a second time.
  const ready = await readReady($, pr, maxAge)
  const limited = limitOf(ready.error)
  const unread = ready.unstarted || limited !== null
  // rlp would not start, or GitHub not answer, for the bots and findings either.
  if (unread) return { pr, closed: false, ready: null, error: ready.error, bots: null, findings: null, unread, limited }
  const known = { pr, closed: ready.value?.closed === true, ready: ready.value, error: ready.error, unread, limited }
  await early({ ...known, bots: null, findings: null })
  const bots = pane ? await readBots($, pr, maxAge) : null
  const findings = pane ? await readReport($, pr, maxAge) : null
  const limits = [limitOf(bots?.error ?? null), limitOf(findings?.error ?? null)]

  return {
    ...known,
    // What a rate limit kept from being read stays as it was.
    bots: limits[0] === null ? bots : null,
    findings: limits[1] === null ? findings : null,
    limited: limits.find(limit => limit !== null) ?? null,
  }
}
