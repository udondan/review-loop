import type { EngineInterface } from 'claude-code'

import type { View } from '../types'

import { ANY_AGE_S, MAX_AGE_S, checkoutPr, checkoutRepos, readBots, readPr, readVersion } from './read'
import { merged, paneShows, shown } from './view'
import type { Bots, Read } from './view'

// The least time the band leaves GitHub alone at a rate limit, also when the
// clocks differ and the reset seems to be over.
const LIMIT_MS = 60_000

// How long the band shows what it read when nothing changed: a little over
// MAX_AGE_S, so the parts it read last are old enough to be read anew.
const STALE_MS = (MAX_AGE_S + 10) * 1_000

/** What a refresh is about to read. */
export type Plan = {
  /** Whether it is about all pull requests the band shows, not some named. */
  all: boolean
  /** The pull request of the checkout, while none is named. */
  checkout: string | null
  /** The pull requests the band shows. */
  prs: string[]
  /** Those of them to read. */
  reads: string[]
  /** The one the pane shows, or would show. */
  current: string | null
}

// gh asks GitHub too: not at a rate limit, nor for a part of the band.
async function checkoutOf($: EngineInterface, v: View, asks: boolean): Promise<string | null> {
  if (!asks) return v.checkout

  return v.named.length === 0 ? checkoutPr($) : null
}

// Until a rate limit resets, nothing is read: rlp asks GitHub for the
// configuration in the repository even when it keeps all the rest. The first
// refresh after that reads all, for what changed in between.
function wanted(v: View, now: number, only?: string[]): string[] | undefined {
  if (v.limited === null) return only

  return now < v.limited ? [] : undefined
}

export async function planned($: EngineInterface, v: View, now: number, named?: string[]): Promise<Plan> {
  const only = wanted(v, now, named)
  const checkout = await checkoutOf($, v, only === undefined)
  const prs = shown({ ...v, checkout })

  return {
    all: only === undefined,
    checkout,
    prs,
    reads: only === undefined ? prs : prs.filter(pr => only.includes(pr)),
    current: paneShows({ ...v, checkout }),
  }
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
// and those not read yet.
export function due(v: View): string[] {
  const current = paneShows(v)

  return v.named.filter(pr => pr === current || v.entries[pr]?.ready == null)
}

/** What a refresh read; `checkout` is undefined when it did not look. */
export type Got = {
  results: Read[]
  checkout?: string | null
  plain: Bots | null
  repos: string[] | null
  cli: View['cli']
}

export async function gathered($: EngineInterface, v: View, plan: Plan, open: boolean): Promise<Got> {
  const { prs, reads, current } = plan
  const results = await Promise.all(
    reads.map(async pr =>
      pr === current
        ? readPr($, pr, { pane: open, maxAge: MAX_AGE_S })
        : readPr($, pr, { pane: false, maxAge: ANY_AGE_S }),
    ),
  )
  // The bots of the configuration alone, which rlp reads without GitHub: the
  // open pane shows from them which bot is on, and without an open pull
  // request it still lists them.
  const none = reads.length === prs.length && results.every(r => r.closed)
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

// When the rate limit resets that `results` tell of, or one known before
// that is not over yet.
function limitAfter(old: number | null, results: Read[], now: number): number | null {
  const found = results.flatMap(r => (r.limited === null ? [] : [Math.max(r.limited, now + LIMIT_MS)]))
  const until = Math.max(old ?? 0, ...found)

  return until > now ? until : null
}

// The view once the refresh that started at `now` read `got`.
export function applied(old: View, got: Got, now: number): View {
  const checkout = got.checkout === undefined ? old.checkout : got.checkout

  return {
    ...merged(old, got.results, checkout, got.plain),
    repos: got.repos ?? old.repos,
    cli: got.cli ?? old.cli,
    limited: limitAfter(old.limited, got.results, now),
  }
}
