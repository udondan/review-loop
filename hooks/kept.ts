// The pull requests the session's calls of rlp named, kept in the plugin's
// store by session: a resume, such as a reload of VS Code, starts the
// session's state afresh, and the band would lose all but the checkout's.
// The store keeps those of the sessions that named one last.

/** The key of the store that keeps them. */
export const KEPT = 'named'
const KEPT_SESSIONS = 20

type Kept = Record<string, { prs: string[]; at: number }>

function asKept(stored: unknown): Kept {
  return typeof stored === 'object' && stored !== null ? (stored as Kept) : {}
}

/** The pull requests the store keeps for a session. */
export function restored(stored: unknown, id: string): string[] {
  return asKept(stored)[id]?.prs ?? []
}

/**
 * What the store keeps once the session named `named`, at `now`; null when
 * that is what it keeps already.
 */
export function kept(stored: unknown, id: string, named: string[], now: number): Kept | null {
  const all = asKept(stored)
  const before = all[id]?.prs ?? []
  if (named.length === before.length && named.every((pr, i) => pr === before[i])) return null
  const last = Object.entries({ ...all, [id]: { prs: named, at: now } })
    .sort(([, a], [, b]) => b.at - a.at)
    .slice(0, KEPT_SESSIONS)

  return Object.fromEntries(last)
}

/** The pull requests of `named`, then those of `more` it lacks. */
export function union(named: string[], more: string[]): string[] {
  return [...new Set([...named, ...more])]
}
