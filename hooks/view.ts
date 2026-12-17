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
}

export const EMPTY: Entry = { ready: null, error: null, list: null, listError: null, report: null, reportError: null }

// The view after a refresh: merged and closed pull requests leave it. One
// whose bots or findings were not read, or could not be, keeps those read
// before, but
// never an old readiness, which would claim a state the head may no longer
// have. A pull request named while the refresh ran keeps its entry.
export function merged(old: View, results: Read[], checkout: string | null, plain: Bots | null): View {
  const closed = new Set(results.filter(r => r.closed).map(r => r.pr))
  const entries: Record<string, Entry> = {}
  for (const pr of old.named) {
    const kept = old.entries[pr]
    if (kept !== undefined) entries[pr] = kept
  }
  for (const { pr, ready, error, bots, findings } of results) {
    if (closed.has(pr)) {
      delete entries[pr]
      continue
    }
    const before = old.entries[pr] ?? EMPTY
    entries[pr] = {
      ready,
      error,
      list: bots?.list ?? before.list,
      listError: bots === null ? before.listError : bots.error,
      report: findings?.report ?? before.report,
      reportError: findings === null ? before.reportError : findings.error,
    }
  }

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

// The bots the pane lists for a pull request. For one of a remote of the
// checkout, whether each bot is on comes from the configuration alone, which
// rlp reads at once, and how it reviewed follows once GitHub answered: so a
// switch shows right away, and no press acts on a state read before it.
export function paneList(v: View, pr: string | null): PaneList {
  const entry = pr === null ? v.plain : v.entries[pr]
  const own = pr !== null && v.repos.includes(pr.split('#')[0]?.toLowerCase() ?? '')
  const local = v.plain.list
  if (!own || local === null) {
    return { list: entry?.list ?? null, error: entry?.listError ?? null, reading: false }
  }
  const reviewed = entry?.list?.bots ?? []
  const bots = local.bots.map(bot => {
    const review = reviewed.find(other => other.bot === bot.bot)?.review

    return review === undefined ? bot : { ...bot, review }
  })

  // What GitHub withheld from the reviews stays said.
  const warning = entry?.list?.warning ?? local.warning

  return { list: { ...local, bots, ...(warning === undefined ? {} : { warning }) }, error: entry?.listError ?? null, reading: entry?.list == null }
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
