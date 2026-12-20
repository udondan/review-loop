import type { Bot, BotList, Entry, Readiness, ReadyBot } from '../types'

/** A run of text and its color, a theme key. */
export type Part = {
  text: string
  color?: 'success' | 'warning' | 'error' | 'subtle'
  /** Drawn as a badge: the text on its color. */
  chip?: boolean
  /** What the part stands for, the same in every line of the band, so the
   * band can put the parts of its lines in columns. */
  slot?: string
  /** What its signs mean, shown under it on hover. */
  legend?: string[]
}

type Tone = Part['color']

const TONE: Record<string, Tone> = {
  clean: 'success',
  waiting: 'warning',
  reviewing: 'warning',
  quota: 'error',
  error: 'error',
  declined: 'subtle',
  unknown: 'subtle',
}

// A bot's state for the head as the band shows it, in a sign.
const MARK: Record<string, string> = {
  waiting: '⏳',
  reviewing: '👀',
  unknown: '?',
  clean: '✓',
  quota: '⏸',
  error: '❗',
  declined: '🚫',
}

// How a bot stands for the head: green when it is done without open
// findings, yellow while it works, red when it has open findings or can't
// review.
function tone(state: string, open: number): Tone {
  if (state === 'findings' || state === 'clean') return open > 0 ? 'error' : 'success'

  return TONE[state]
}

// What a bot's state for the head means, in words.
const SAY: Record<string, string> = {
  waiting: 'waiting',
  reviewing: 'reviewing',
  unknown: 'unknown',
  clean: 'no findings',
  findings: 'findings',
  quota: 'over quota',
  error: 'failed',
  declined: 'declined',
}

// A bot's state for the head in a sign: findings are a cross while one is
// open, else a check.
function sign(state: string, open: number): string {
  if (state === 'findings' || state === 'clean') return open > 0 ? '✗' : '✓'

  return MARK[state] ?? state
}

// A bot in the band: its name, then its state for the head in a sign, with
// its open findings, or how far a clean streak has come.
export function brief(bot: ReadyBot, open: number): Part {
  const passes = bot.passes ?? 0
  const more = !bot.ready && (bot.needed ?? 0) > passes && passes > 0
  const streak = more ? ` ${passes}/${bot.needed}` : ''
  const count = open > 0 ? ` ${open}` : ''
  const text = `${bot.bot} ${sign(bot.state, open)}${count}${streak}`
  if (bot.waived) return { text: `${text} (waived)`, color: 'subtle' }

  return { text, color: tone(bot.state, open) }
}

function plural(n: number, one: string, many = `${one}s`): string {
  return `${n} ${n === 1 ? one : many}`
}

// A colored circle for each tone: a native button draws its label in one
// color, an emoji keeps its own.
const DOT: Record<NonNullable<Tone>, string> = { error: '🔴', warning: '🟡', success: '🟢', subtle: '⚪' }

/** Counts by their color, each after its circle; a count of 0 is left out. */
export function dots(counts: [NonNullable<Tone>, number][]): string {
  return counts
    .filter(([, n]) => n > 0)
    .map(([color, n]) => `${DOT[color]} ${n}`)
    .join('  ')
}

// The checks of the head in one badge: how many failed, run and passed, red
// while one failed, yellow while one runs. None without a check.
function checks(ready: Readiness): Part[] {
  const failed = ready.checks.filter(c => c.state === 'failure').length
  const running = ready.checks.filter(c => c.state === 'pending').length
  const passed = (ready.passed ?? []).filter(c => c.skipped !== true).length
  if (failed + running + passed === 0) return []
  const color = failed > 0 ? 'error' : running > 0 ? 'warning' : 'success'
  const text = `checks ${dots([['error', failed], ['warning', running], ['success', passed]])}`

  return [{ text, color, legend: ['🔴 failed', '🟡 running', '🟢 passed'] }]
}

// The open review threads no active bot answers for, such as those of
// people: the badge of a bot counts its own.
function people(ready: Readiness): number {
  return ready.open_threads.filter(thread => !ready.bots.some(bot => bot.bot === thread.bot)).length
}

/**
 * Whether the pull request can be merged, as far as it is not its checks or
 * its bots: ready, or a conflict, a base it lags behind and the open threads
 * of people. Long, a badge for each in words; else one badge of signs, which
 * a hover explains. A merged or closed one says only that.
 */
export function merge(ready: Readiness, long = false): Part[] {
  if (ready.closed) return [{ text: ready.merged === true ? 'merged' : 'closed', color: 'subtle' }]
  if (ready.ready) return [{ text: '✓ ready', color: 'success' }]
  const threads = people(ready)
  const parts: Part[] = []
  if (ready.conflict) parts.push({ text: '💥 conflict with its base', color: 'error' })
  if (ready.behind) parts.push({ text: '⏬ behind its base', color: 'warning' })
  if (threads > 0) parts.push({ text: `💬 ${plural(threads, 'open thread')}`, color: 'error' })
  if (long || parts.length === 0) return parts
  const signs = [ready.conflict ? '💥' : '', ready.behind ? '⏬' : '', threads > 0 ? `💬 ${threads}` : '']
  const color = ready.conflict || threads > 0 ? 'error' : 'warning'

  return [{ text: signs.filter(sign => sign !== '').join(' '), color, legend: parts.map(part => part.text) }]
}

// The line of a pull request in the band, after its name: a badge of its
// checks, one of whether it can be merged, then one for each active bot
// with how it reviewed the head. Each stands in its slot, so a badge a line
// lacks leaves a gap and the others stay in their columns. A merged or
// closed one has a single badge that says so.
export function line(entry: Entry | undefined): Part[] {
  if (entry === undefined || (entry.ready === null && entry.error === null)) return [{ text: '…', slot: 'status:0' }]
  if (entry.ready === null) return [{ text: entry.error ?? '', color: 'error', slot: 'status:0' }]
  const { ready } = entry
  if (ready.closed) return merge(ready).map(part => ({ ...part, slot: 'status:0', chip: true }))
  const open = (bot: string) => ready.open_threads.filter(thread => thread.bot === bot).length
  const parts = [
    ...checks(ready).map(part => ({ ...part, slot: 'status:0' })),
    ...merge(ready).map(part => ({ ...part, slot: 'status:1' })),
    ...ready.bots.map(bot => ({ ...brief(bot, open(bot.bot)), slot: `bot:${bot.bot}` })),
  ]

  return parts.map(part => ({ ...part, chip: true }))
}

// The line of the band while GitHub's rate limit is used up: when, by the
// local time, the band asks GitHub again.
export function limitLine(until: number): string {
  const at = new Date(until)
  const two = (n: number) => String(n).padStart(2, '0')

  return `⏸ GitHub API limit reached, reading again at ${two(at.getHours())}:${two(at.getMinutes())}`
}

// The color of a pull request's name: green when ready, red when something
// failed, yellow while it waits, gray once merged or closed.
export function prTone(entry: Entry | undefined): Tone {
  if (entry?.ready?.closed === true) return 'subtle'
  if (entry?.ready?.ready === true) return 'success'
  if (line(entry).some(part => part.color === 'error')) return 'error'

  return 'warning'
}

// The pane's word for the bot's last review of the head: `clean`, the
// findings still open, or `resolved` once none is.
function last(state: string, open: number): string {
  if (state === 'clean') return 'clean'
  if (state === 'findings') return open > 0 ? `${open} open` : 'resolved'

  return SAY[state] ?? state
}

// The ends of a bot's review rounds.
const ROUND = ['clean', 'findings', 'quota', 'error', 'declined'] as const

// A bot in the pane: its name, the sign and word of its state, and, while
// it is on, its reviews of the pull request and the findings it raised;
// `busy` while a press switches it. Each part is a column of the tab.
export function row(bot: Bot, busy = false): Part[] {
  const off = bot.active === 'off'
  const name: Part = { text: bot.bot, color: off ? 'subtle' : undefined }
  if (busy) return [name, { text: '◌', color: 'subtle' }, { text: 'switching…', color: 'subtle' }]
  const review = bot.review
  if (review === undefined) return [name]
  const open = review.findings.open
  const color = off ? 'subtle' : tone(review.state, open)
  const parts: Part[] = [name, { text: sign(review.state, open), color }, { text: last(review.state, open), color }]
  if (off) return parts
  const { rounds, findings } = review
  const total = ROUND.reduce((sum, key) => sum + rounds[key], 0)
  const details = [plural(total, 'review')]
  if (rounds.pending > 0) details.push(`${rounds.pending} pending`)
  if (findings.total > 0) details.push(`${plural(findings.total, 'finding')}, ${findings.open} open`)
  parts.push({ text: details.join(' · '), color: 'subtle' })

  return parts
}
