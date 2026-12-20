// How long merged and closed pull requests stay in the band and the pane.

const MINUTE_MS = 60_000

/**
 * How long one stays, in ms, as the option `keepMerged` says: a whole number
 * of minutes, 0 for not at all. Anything else counts as `manual`: until it
 * is removed.
 */
export function keepOf(option: unknown): number {
  const text = String(option ?? '').trim()

  return /^\d+$/.test(text) ? Number(text) * MINUTE_MS : Number.POSITIVE_INFINITY
}

/** Those of `ended`, each with the time it was seen closed, that stayed for `keep` at `now`. */
export function expired(ended: Record<string, number>, keep: number, now: number): string[] {
  return Object.keys(ended).filter(pr => now - (ended[pr] ?? now) >= keep)
}
