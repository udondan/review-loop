import type { Bot, BotList, Entry, View } from '../types'

// A pull request as rlp takes it: its URL, owner/repo#123 or
// github:owner/repo#123. Each is turned into owner/repo#123.
const PR =
  /https:\/\/github\.com\/([\w.-]+\/[\w.-]+)\/pull\/(\d+)|(?:github:)?([\w.-]+\/[\w.-]+)#(\d+)/

export function prOf(text: string): string | null {
  const found = text.match(PR)
  if (!found) return null

  return found[1] ? `${found[1]}#${found[2]}` : `${found[3]}#${found[4]}`
}

// A call of rlp in a shell command: as a word at the start or after a pipe,
// `&&`, `;` or a path.
const RLP = /(?:^|[\s;&|(/])rlp\s/g

// A quoted argument that is just a pull request.
const QUOTED_PR = new RegExp(`^(?:${PR.source})$`)

// The pull request the last call of rlp in a shell command names, leaving
// out quoted text such as a reason unless it is just a pull request: null if
// it names none, undefined if it runs no rlp.
export function commandPr(command: string): string | null | undefined {
  // Quoted text is an argument, never a command: drop it before looking for
  // calls, but keep a quoted pull request.
  const bare = command.replace(
    /"((?:[^"\\]|\\.)*)"|'([^']*)'/g,
    (_, double?: string, single?: string) => {
      const inner = double ?? single ?? ''

      return QUOTED_PR.test(inner) ? inner : ''
    },
  )
  const calls = [...bare.matchAll(RLP)]
  const last = calls.at(-1)
  if (last === undefined) return undefined
  const call = bare.slice(last.index + last[0].indexOf('rlp')).split(/&&|\|\||[;|\n]/)[0] ?? ''

  return prOf(call)
}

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

// One line per bot in the pane: whether it is on, its state, how many of its
// reviews passed, how many are pending and how many findings it raised.
export function row(bot: Bot): string {
  const mark = bot.active === 'on' ? '●' : bot.active === 'off' ? '○' : '◌'
  const parts = [`${mark} ${bot.bot}`]
  const review = bot.review
  if (review !== undefined) {
    const { rounds, findings } = review
    const passed = rounds.clean + rounds.findings
    const done = passed + rounds.quota + rounds.error + rounds.declined
    parts.push(review.state, `passed ${passed}/${done}`)
    if (rounds.pending > 0) parts.push(`${rounds.pending} pending`)
    parts.push(`findings ${findings.total} (${findings.open} open)`)
  }

  return parts.join('  ')
}

const MARK: Record<string, string> = {
  waiting: '…',
  reviewing: '⟳',
  unknown: '?',
  clean: '✓',
  findings: '✗',
  quota: '⏸',
  error: '!',
  declined: '–',
}

// A bot in the band: its state for the head, and its open findings.
export function brief(bot: Bot): string {
  const review = bot.review
  if (review === undefined) return `${bot.bot} …`
  const open = review.findings.open > 0 ? ` ${review.findings.open} open` : ''

  const mark = MARK[review.state]

  return `${bot.bot} ${mark === undefined ? "" : `${mark} `}${review.state}${open}`
}

// The line of a pull request in the band: the bots that count for it.
export function line(pr: string, entry: Entry | undefined): string {
  if (entry === undefined || (entry.list === null && entry.error === null)) return `${pr}  …`
  if (entry.list === null) return `${pr}  ${entry.error}`
  const bots = entry.list.bots.filter(
    bot => bot.active === 'on' || (bot.active === 'auto' && bot.review !== undefined),
  )
  const text = bots.length > 0 ? bots.map(brief).join(' · ') : 'no active bot'

  return `${pr}  ${text}`
}

export const SOURCE: Record<BotList['source'], string> = {
  local: 'chosen for this checkout',
  user: 'chosen in your configuration',
  repo: 'chosen by the repository',
  default: 'none chosen: a bot counts if it takes part',
}

/** What a refresh read of a pull request. */
export type Read = { pr: string; closed: boolean; entry: Entry }

// The view after a refresh: merged and closed pull requests leave it, and
// one rlp can't read keeps the bots it read before. A pull request named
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
    else entries[pr] = { list: entry.list ?? old.entries[pr]?.list ?? null, error: entry.error }
  }

  return {
    ...old,
    named: old.named.filter(pr => !closed.has(pr)),
    checkout: checkout !== null && closed.has(checkout) ? null : checkout,
    entries,
    plain: plain ?? old.plain,
  }
}
