import type { BotList, Entry, Readiness, Report, View } from '../types'

// The pull requests the band shows: those named, or else the checkout's.
export function shown(v: View): string[] {
  if (v.named.length > 0) return v.named
  return v.checkout === null ? [] : [v.checkout]
}

// The pull request the pane shows: the one chosen, or else the last shown.
export function paneShows(v: View): string | null {
  const prs = shown(v)
  if (v.selected !== null && prs.includes(v.selected)) return v.selected

  return prs.at(-1) ?? null
}

// The view once a call of rlp named `pr`. What the pane shows is the user's
// choice: an open pane (`up`) stays on its pull request while others join,
// unless that one gives way, as the checkout's does to the first one named.
export function naming(old: View, pr: string, up: boolean): View {
  const named = old.named.includes(pr) ? old.named : [...old.named, pr]
  const next = { ...old, named }
  if (!up) return next
  const before = paneShows(old)

  return { ...next, selected: before !== null && named.includes(before) ? before : pr }
}

/** The bots rlp listed, or why it could not. */
export type Bots = { list: BotList | null; error: string | null }

/** The findings rlp reported, or why it could not. */
export type Findings = { report: Report | null; error: string | null }

/**
 * What a refresh read of a pull request: its readiness, and its bots and
 * findings if the pane is open on it.
 */
export type Read = {
  pr: string
  closed: boolean
  ready: Readiness | null
  error: string | null
  bots: Bots | null
  findings: Findings | null
  /** Whether rlp did not start or GitHub's rate limit is used up, so nothing was read at all. */
  unread: boolean
  /** When GitHub's rate limit resets, in ms, if it kept something from being read. */
  limited: number | null
}

export const EMPTY: Entry = { ready: null, error: null, list: null, listError: null, report: null, reportError: null }

// The entry of a pull request after it was read. One whose bots or findings
// were not read, or could not be, keeps those read before, but never an old
// readiness, which would claim a state the head may no longer have, unless
// nothing could be read at all.
function entryAfter(kept: Entry | undefined, read: Read): Entry {
  const before = kept ?? EMPTY
  // A pull request shown before keeps what was read of it when rlp did not
  // start, for a moment such as a removed working directory; only one never
  // read shows why. The band tells of a rate limit by itself.
  if (read.unread && (read.limited !== null || kept !== undefined)) return before
  const { ready, error, bots, findings } = read

  return {
    ready,
    error,
    list: bots?.list ?? before.list,
    listError: bots === null ? before.listError : bots.error,
    report: findings?.report ?? before.report,
    reportError: findings === null ? before.reportError : findings.error,
  }
}

// The view after a refresh: merged and closed pull requests leave it. A pull
// request the refresh did not read, such as one named while it ran, keeps its
// entry.
export function merged(old: View, results: Read[], checkout: string | null, plain: Bots | null): View {
  const closed = new Set(results.filter(r => r.closed).map(r => r.pr))
  const stays = (pr: string) => !closed.has(pr) && (pr === checkout || old.named.includes(pr))
  const entries = Object.fromEntries([
    ...Object.entries(old.entries).filter(([pr]) => stays(pr)),
    ...results.filter(r => !r.closed).map(r => [r.pr, entryAfter(old.entries[r.pr], r)] as const),
  ])

  return {
    ...old,
    named: old.named.filter(pr => !closed.has(pr)),
    checkout: checkout !== null && closed.has(checkout) ? null : checkout,
    entries,
    plain: plain === null ? old.plain : { ...EMPTY, list: plain.list ?? old.plain.list, listError: plain.error },
  }
}

/** The bots the pane lists, why they could not be read, and whether their reviews are still read. */
export type PaneList = { list: BotList | null; error: string | null; reading: boolean }

// The bots the pane lists for a pull request. Its labels switch bots, so
// once rlp read them, the list of the pull request counts alone. For one of
// a remote of the checkout, the configuration, which rlp reads at once,
// stands in until then.
export function paneList(v: View, pr: string | null): PaneList {
  const entry = pr === null ? v.plain : v.entries[pr]
  const own = pr !== null && v.repos.includes(pr.split('#')[0]?.toLowerCase() ?? '')
  const local = v.plain.list
  const error = entry?.listError ?? null
  if (!own || local === null || entry?.list != null) {
    return { list: entry?.list ?? null, error, reading: false }
  }

  return { list: local, error, reading: true }
}

// The entries with `bot` switched `verb` for the pull request `pr` alone:
// another one may take its bots from another configuration.
export function flipped(
  entries: View['entries'],
  { pr: switched, bot, verb }: { pr: string | null; bot: string; verb: 'on' | 'off' },
): View['entries'] {
  return Object.fromEntries(
    Object.entries(entries).map(([pr, entry]) => {
      const list = entry.list
      if (list == null || pr !== switched) return [pr, entry]
      const bots = list.bots.map(b => (b.bot === bot ? { ...b, active: verb } : b))

      return [pr, { ...entry, list: { ...list, bots } }]
    }),
  )
}
