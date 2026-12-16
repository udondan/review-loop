import type { Entry, View } from '../types'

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

/** What a refresh read of a pull request. */
export type Read = { pr: string; closed: boolean; entry: Entry }

// The view after a refresh: merged and closed pull requests leave it, and
// one rlp can't read keeps the bots it read before, but not whether it was
// ready. A pull request named
// while the refresh ran keeps its entry.
export function merged(
  old: View,
  results: Read[],
  checkout: string | null,
  plain: Entry | null,
): View {
  const closed = new Set(results.filter(r => r.closed).map(r => r.pr))
  const entries: Record<string, Entry> = {}
  for (const pr of old.named) {
    const kept = old.entries[pr]
    if (kept !== undefined) entries[pr] = kept
  }
  for (const { pr, entry } of results) {
    if (closed.has(pr)) delete entries[pr]
    else {
      const before = old.entries[pr]
      entries[pr] = {
        list: entry.list ?? before?.list ?? null,
        // An old readiness would claim a state the head may no longer have.
        ready: entry.ready,
        error: entry.error,
      }
    }
  }

  return {
    ...old,
    named: old.named.filter(pr => !closed.has(pr)),
    checkout: checkout !== null && closed.has(checkout) ? null : checkout,
    entries,
    plain: plain ?? old.plain,
  }
}
