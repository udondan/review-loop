import type { EngineInterface } from 'claude-code'

import type { View } from '../types'

import { ANY_AGE_S, ENDED_AGE_S, MAX_AGE_S, checkoutPr, checkoutRepos, readBots, readPr, readVersion } from './read'
import type { Early } from './read'
import { active, endedOf, isComplete, isDone, isEnded, merged, paneShows } from './view'
import type { Bots, Moment, Read } from './view'

// The least time the band leaves GitHub alone at a rate limit, also when the
// clocks differ and the reset seems to be over.
const LIMIT_MS = 60_000

// How long the band shows what it read when nothing changed: a little over
// MAX_AGE_S, so the parts it read last are old enough to be read anew.
const STALE_MS = (MAX_AGE_S + 10) * 1_000

// How long the band goes without asking whether the pull requests the pane
// does not show are still open: a little over the five minutes after which rlp
// reads the state of one anew, however old the rest may be.
const STATE_MS = 310_000

/** What a refresh is about to read. */
export type Plan = {
  /** Whether it is about all pull requests the band shows, not some named. */
  all: boolean
  /** The pull request of the checkout, while none is named. */
  checkout: string | null
  /** The open pull requests the band shows. */
  active: string[]
  /** The pull requests to read. */
  reads: string[]
  /** The one the pane shows, or would show. */
  current: string | null
}

// gh asks GitHub too: not at a rate limit, nor for a part of the band. It
// still finds the pull request of the branch after that one ended.
async function checkoutOf($: EngineInterface, v: View, asks: boolean): Promise<string | null> {
  if (!asks) return v.checkout

  const found = v.named.length === 0 ? await checkoutPr($) : null

  return found !== null && isDone(v, found) ? null : found
}

// Until a rate limit resets, nothing is read: rlp asks GitHub for the
// configuration in the repository even when it keeps all the rest. The first
// refresh after that reads all, for what changed in between.
function wanted(v: View, now: number, only?: string[]): string[] | undefined {
  if (v.limited === null) return only

  return now < v.limited ? [] : undefined
}

// The ended pull requests to read without being asked: those never read, as
// after a resume, and the one of the open pane until all it shows was read.
function endedReads(v: View, current: string | null, up: boolean): string[] {
  return endedOf(v).filter(pr => v.entries[pr]?.ready == null || (up && pr === current && !isComplete(v, pr)))
}

// What a refresh at `now` reads; `up` tells whether the pane is open. A call
// of rlp may name an ended pull request, or one removed: it may be open again.
export async function planned($: EngineInterface, old: View, { now, up }: Pick<Moment, 'now' | 'up'>, named?: string[]): Promise<Plan> {
  const only = wanted(old, now, named)
  const checkout = await checkoutOf($, old, only === undefined)
  const v = { ...old, checkout }
  const open = active(v)
  const current = paneShows(v)
  const reads =
    only === undefined
      ? [...open, ...endedReads(v, current, up)]
      : [...open, ...endedOf(v), ...v.removed].filter(pr => only.includes(pr))

  return { all: only === undefined, checkout, active: open, reads, current }
}

// Whether what the band read last, at `looked`, is old. At a rate limit, it
// counts as old only after the reset.
export function isStale(v: View, looked: number, now: number): boolean {
  return v.limited === null ? now - looked >= STALE_MS : now >= v.limited
}

// Whether to read all once the band is old: without a named pull request, the
// checkout may have another one by now, and after a rate limit, any of them
// may have changed.
export function allDue(v: View): boolean {
  return v.named.length === 0 || v.limited !== null
}

// The pull requests to read once the band is old: the one the pane shows,
// unless it ended and all of it was read, and those not read yet; `up` tells
// whether the pane is open.
export function due(v: View, up: boolean): string[] {
  const current = paneShows(v)

  return [...v.named.filter(pr => pr === current || v.entries[pr]?.ready == null), ...endedReads(v, current, up)]
}

// The pull requests to look at whether they are still open, once `checked`, the
// last time of that, is long ago: those the pane does not show, as the one it
// shows is read more often. rlp asks GitHub only whether their state changed,
// which costs nothing of the rate limit if it did not.
export function unchecked(v: View, checked: number, now: number): string[] {
  if (v.limited !== null || now - checked < STATE_MS) return []
  const current = paneShows(v)

  return active(v).filter(pr => pr !== current)
}

// Whether a refresh looks at all of them.
export function checksAll({ active: open, reads, current }: Plan): boolean {
  return open.every(pr => pr === current || reads.includes(pr))
}

/** What a refresh read; `checkout` is undefined when it did not look. */
export type Got = {
  results: Read[]
  checkout?: string | null
  plain: Bots | null
  repos: string[] | null
  cli: View['cli']
}

export async function gathered($: EngineInterface, v: View, plan: Plan, open: boolean, early: Early): Promise<Got> {
  const { reads, current } = plan
  const results = await Promise.all(
    reads.map(async pr =>
      pr === current
        ? // Of an ended one, rlp keeps what was read after it ended, and little changes.
          readPr($, pr, { pane: open, maxAge: isEnded(v, pr) ? ENDED_AGE_S : MAX_AGE_S }, early)
        : readPr($, pr, { pane: false, maxAge: ANY_AGE_S }, early),
    ),
  )
  // The bots of the configuration alone, which rlp reads without GitHub: the
  // open pane shows from them which bot is on, and without an open pull
  // request it still lists them.
  const none = plan.active.every(pr => results.some(r => r.pr === pr && r.closed))
  const plain = open || none ? await readBots($, null) : null
  const repos = await checkoutRepos($)
  // The open pane tells the version of rlp; once read, it stays, unless rlp
  // did not run.
  const cli = open && v.cli?.version == null ? { version: await readVersion($) } : null

  return { results, checkout: plan.all ? plan.checkout : undefined, plain, repos, cli }
}

// The refresh that last saved each part: a pull request, or what all share.
const saved = new Map<string, number>()

// Each refresh has a number. One saves what it read of a pull request unless
// a later one already did, so a slow one can't bring back an older state, and
// a new one never throws away what an earlier one finished.
function latest(part: string, mine: number): boolean {
  if (mine < (saved.get(part) ?? 0)) return false
  saved.set(part, mine)

  return true
}

// What the refresh `mine` read and no later one saved already. If a later one
// read the pull request of the checkout, it also knows whether that is closed.
export function newest(got: Got, mine: number): Got {
  const results = got.results.filter(r => latest(r.pr, mine))
  const outdated = got.results.some(r => r.pr === got.checkout && !results.includes(r))
  const checkout = got.checkout !== undefined && !outdated && latest('checkout', mine) ? got.checkout : undefined
  if (latest('rest', mine)) return { ...got, results, checkout }

  return { results, checkout, plain: null, repos: null, cli: null }
}

// The view with a pull request whose readiness the refresh `mine` just read,
// while it still reads the rest: a merge shows without waiting for the bots
// and findings of the open pane, or for other pull requests.
export function appliedEarly(old: View, read: Read, plan: Plan, mine: number, at: Moment): View {
  if (!latest(read.pr, mine)) return old
  // One just found for the checkout shows too, unless a later refresh looked.
  const found = plan.all && read.pr === plan.checkout && latest('checkout', mine)

  return merged(old, [read], found ? plan.checkout : old.checkout, null, at)
}

// When the rate limit resets that `results` tell of, or one known before
// that is not over yet.
function limitAfter(old: number | null, results: Read[], now: number): number | null {
  const found = results.flatMap(r => (r.limited === null ? [] : [Math.max(r.limited, now + LIMIT_MS)]))
  const until = Math.max(old ?? 0, ...found)

  return until > now ? until : null
}

// The view once the refresh that started at `at` read `got`.
export function applied(old: View, got: Got, at: Moment): View {
  const checkout = got.checkout === undefined ? old.checkout : got.checkout

  return {
    ...merged(old, got.results, checkout, got.plain, at),
    repos: got.repos ?? old.repos,
    cli: got.cli ?? old.cli,
    limited: limitAfter(old.limited, got.results, at.now),
  }
}
