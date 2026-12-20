import type { BotList, Entry, Readiness, Report, View } from '../types'

// The open pull requests: those named, or else the checkout's.
export function active(v: View): string[] {
  if (v.named.length > 0) return v.named
  return v.checkout === null ? [] : [v.checkout]
}

// The merged and closed pull requests that are still shown, the newest first.
export function endedOf(v: View): string[] {
  return Object.entries(v.ended)
    .sort(([, a], [, b]) => b - a)
    .map(([pr]) => pr)
}

// The pull requests the band shows: the open ones, then the ended ones.
export function shown(v: View): string[] {
  return [...active(v), ...endedOf(v)]
}

/** Whether a pull request is merged or closed and still shown. */
export function isEnded(v: View, pr: string | null): boolean {
  return pr !== null && v.ended[pr] !== undefined
}

/** Whether the session is done with a pull request: it ended, or was removed after that. */
export function isDone(v: View, pr: string): boolean {
  return isEnded(v, pr) || v.removed.includes(pr)
}

// Whether all the pane shows of an ended pull request was read. Nothing of
// it changes by itself any more, so it needs no other read.
export function isComplete(v: View, pr: string): boolean {
  const entry = v.entries[pr]

  return isEnded(v, pr) && entry?.ready != null && entry.list !== null && entry.report !== null
}

// The pull request the pane shows: the one chosen, or else the last open one,
// or the one that ended last.
export function paneShows(v: View): string | null {
  if (v.selected !== null && shown(v).includes(v.selected)) return v.selected

  return active(v).at(-1) ?? endedOf(v)[0] ?? null
}

// The view once a call of rlp named `pr`. What the pane shows is the user's
// choice: an open pane (`up`) stays on its pull request while others join,
// unless that one gives way, as the checkout's does to the first one named.
// One that ended joins again only once it is read and open. A closed pane
// opens on the one that joined rather than on one that ended.
export function naming(old: View, pr: string, up: boolean): View {
  if (isDone(old, pr)) return old
  const named = old.named.includes(pr) ? old.named : [...old.named, pr]
  const next = { ...old, named }
  if (!up) return isEnded(old, old.selected) ? { ...next, selected: null } : next
  const before = paneShows(old)

  return { ...next, selected: before !== null && shown(next).includes(before) ? before : pr }
}

// The view without the ended pull requests `prs`, which stay away from now on.
export function without(old: View, prs: string[]): View {
  const gone = prs.filter(pr => isEnded(old, pr))
  const rest = <T>(all: Record<string, T>) =>
    Object.fromEntries(Object.entries(all).filter(([pr]) => !gone.includes(pr)))

  return { ...old, ended: rest(old.ended), entries: rest(old.entries), removed: [...old.removed, ...gone] }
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

/** When a refresh started, how long ended pull requests stay, in ms, and whether the pane is open. */
export type Moment = { now: number; keep: number; up: boolean }

// The ended pull requests after a refresh read `results`: those found closed
// join, if they were shown as open before, and those found open again leave.
// One already closed when it was first seen for the checkout does not join:
// an old branch would show it forever.
function endedAfter(old: View, results: Read[], { now, keep }: Moment): View['ended'] {
  const ended = { ...old.ended }
  for (const { pr, closed, ready } of results) {
    const known = old.named.includes(pr) || old.checkout === pr
    if (closed && known && keep > 0 && !old.removed.includes(pr)) ended[pr] ??= now
    if (!closed && ready !== null) delete ended[pr]
  }

  return ended
}

// The entry after a read of a pull request that may have ended. One that just
// did keeps no bots and findings from before, which may lack what came last:
// the pane reads them anew. Later, it stays as it was when a read failed,
// since nothing of it changes any more.
function entryOf(old: View, read: Read): Entry {
  const before = old.entries[read.pr]
  const after = entryAfter(before, read)
  if (read.closed && !isEnded(old, read.pr)) {
    return { ...after, list: read.bots?.list ?? null, report: read.findings?.report ?? null }
  }
  if (!isEnded(old, read.pr) || after.ready !== null || before?.ready == null) return after

  return { ...after, ready: before.ready, error: before.error }
}

// The view after a refresh: merged and closed pull requests move to the
// ended ones, and an open pane stays on its pull request when that one does.
// A pull request the refresh did not read, such as one named while it ran,
// keeps its entry.
export function merged(old: View, results: Read[], checkout: string | null, plain: Bots | null, at: Moment): View {
  const closed = new Set(results.filter(r => r.closed).map(r => r.pr))
  const reopened = results.filter(r => !r.closed && r.ready !== null && isDone(old, r.pr)).map(r => r.pr)
  const ended = endedAfter(old, results, at)
  const current = paneShows(old)
  const next = {
    ...old,
    named: [...old.named.filter(pr => !closed.has(pr)), ...reopened],
    checkout: checkout !== null && closed.has(checkout) ? null : checkout,
    ended,
    removed: old.removed.filter(pr => !reopened.includes(pr)),
    selected: at.up && current !== null && ended[current] !== undefined ? current : old.selected,
    plain: plain === null ? old.plain : { ...EMPTY, list: plain.list ?? old.plain.list, listError: plain.error },
  }
  const stays = (pr: string) => pr === next.checkout || next.named.includes(pr) || isEnded(next, pr)
  const entries = { ...old.entries, ...Object.fromEntries(results.map(r => [r.pr, entryOf(old, r)])) }

  return { ...next, entries: Object.fromEntries(Object.entries(entries).filter(([pr]) => stays(pr))) }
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
