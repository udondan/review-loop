import type { View } from '../types'

// The pull requests the session's calls of rlp named, and those merged or
// closed since, kept in the plugin's store by session: a resume, such as a
// reload of VS Code, starts the session's state afresh, and the band would
// lose all but the checkout's. The store keeps those of the sessions that
// changed theirs last.

/** The key of the store that keeps them. */
export const KEPT = 'named'
const KEPT_SESSIONS = 20

/** The part of the view the store keeps. */
export type Part = Pick<View, 'named' | 'ended' | 'removed'>

// An older version of the plugin stored neither `ended` nor `removed`.
type Stored = { prs: string[]; ended?: Record<string, number>; removed?: string[]; at: number }
type Kept = Record<string, Stored>

function asKept(stored: unknown): Kept {
  return typeof stored === 'object' && stored !== null ? (stored as Kept) : {}
}

/** What the store keeps for a session. */
export function restored(stored: unknown, id: string): Part {
  const found = asKept(stored)[id]

  return { named: found?.prs ?? [], ended: found?.ended ?? {}, removed: found?.removed ?? [] }
}

// The same text for the same pull requests and times.
function signature({ named, ended, removed }: Part): string {
  return JSON.stringify([named, Object.entries(ended), removed])
}

/**
 * What the store keeps once the session shows `part`, at `now`; null when
 * that is what it keeps already.
 */
export function kept(stored: unknown, id: string, part: Part, now: number): Kept | null {
  if (signature(part) === signature(restored(stored, id))) return null
  const { named, ended, removed } = part
  const last = Object.entries({ ...asKept(stored), [id]: { prs: named, ended, removed, at: now } })
    .sort(([, a], [, b]) => b.at - a.at)
    .slice(0, KEPT_SESSIONS)

  return Object.fromEntries(last)
}

/** The pull requests of `named`, then those of `more` it lacks. */
export function union(named: string[], more: string[]): string[] {
  return [...new Set([...named, ...more])]
}
