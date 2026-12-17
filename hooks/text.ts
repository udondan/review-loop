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

// How a bot stands for the head: green when it is done without open
// findings, yellow while it works, red when it has open findings or can't
// review.
function tone(state: string, open: number): Tone {
  if (state === 'findings') return open > 0 ? 'error' : 'success'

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

// A bot's state for the head, in words: with its open findings, or how far
// a clean streak has come.
function say(bot: ReadyBot, open: number): string {
  // A clean streak waits for more reviews of the head than the bot has.
  const passes = bot.passes ?? 0
  const more = !bot.ready && (bot.needed ?? 0) > passes && passes > 0
  const streak = more ? `, ${passes} of ${bot.needed} reviews` : ''
  if (bot.state === 'findings') return open > 0 ? `${open} open` : `findings resolved${streak}`
  const text = SAY[bot.state] ?? bot.state

  return `${text}${streak}${open > 0 ? `, ${open} open` : ''}`
}

// A bot in the band: its name, then its state for the head.
export function brief(bot: ReadyBot, open: number): Part {
  const mark = MARK[bot.state]
  const text = `${bot.bot}: ${mark === undefined ? '' : `${mark} `}${say(bot, open)}`
  if (bot.waived) return { text: `${text} (waived)`, color: 'subtle' }

  return { text, color: tone(bot.state, open) }
}

function plural(n: number, one: string, many = `${one}s`): string {
  return `${n} ${n === 1 ? one : many}`
}

// What keeps a pull request from being ready, as far as it is not its bots:
// checks, open threads, a conflict, a base it lags behind.
export function status(ready: Readiness): Part[] {
  if (ready.ready) return [{ text: '✓ ready', color: 'success' }]
  const failed = ready.checks.filter(c => c.state === 'failure').length
  const running = ready.checks.filter(c => c.state === 'pending').length
  const parts: Part[] = []
  if (failed > 0) parts.push({ text: `✗ ${plural(failed, 'check')} failed`, color: 'error' })
  if (running > 0) parts.push({ text: `… ${plural(running, 'check')} running`, color: 'warning' })
  if (ready.open_threads.length > 0) {
    parts.push({ text: plural(ready.open_threads.length, 'open thread'), color: 'error' })
  }
  if (ready.conflict) parts.push({ text: 'conflict', color: 'error' })
  if (ready.behind) parts.push({ text: 'behind its base', color: 'warning' })

  return parts
}

// The states in which a bot will not review the head without help, in
// words for the band.
const STUCK: Record<string, string> = {
  declined: 'declined',
  quota: 'over quota',
  error: 'failed',
}

// What the bots keep a pull request waiting for, when nothing else does: a
// badge for each bot that will not review the head, else that it waits for
// the reviews still to come.
function blocking(ready: Readiness): Part[] {
  const stuck = ready.bots
    .filter(bot => !bot.ready && !bot.waived && STUCK[bot.state] !== undefined)
    .map(bot => ({ text: `${bot.bot} ${STUCK[bot.state]}`, color: 'error' as const }))

  return stuck.length > 0 ? stuck : [{ text: '… waiting for reviews', color: 'warning' }]
}

// The line of a pull request in the band, after its name: a badge for
// whether it can be merged or each thing that keeps it from that, then a
// badge for each active bot with how it reviewed the head.
export function line(entry: Entry | undefined): Part[] {
  if (entry === undefined || (entry.ready === null && entry.error === null)) return [{ text: '…' }]
  if (entry.ready === null) return [{ text: entry.error ?? '', color: 'error' }]
  const { ready } = entry
  const open = (bot: string) => ready.open_threads.filter(thread => thread.bot === bot).length
  const merge = status(ready)
  // The badges of what keeps it waiting stand by their place, the bots by
  // their names.
  const waits = (merge.length > 0 ? merge : blocking(ready)).map((part, i) => ({ ...part, slot: `status:${i}` }))
  const bots = ready.bots.map(bot => ({ ...brief(bot, open(bot.bot)), slot: `bot:${bot.bot}` }))
  const parts = [...waits, ...(bots.length > 0 ? bots : [{ text: 'no active bot', color: 'subtle' as const, slot: 'bot:' }])]

  return parts.map(part => ({ ...part, chip: true }))
}

// The color of a pull request's name: green when ready, red when something
// failed, yellow while it waits.
export function prTone(entry: Entry | undefined): Tone {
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

// A bot in the pane: whether it is on, its state and, while it is on, its
// reviews of the pull request and the findings it raised; `busy` while a
// press switches it.
export function row(bot: Bot, busy = false): Part[] {
  if (busy) return [{ text: `◌ ${bot.bot}` }, { text: 'switching…', color: 'subtle' }]
  const mark = bot.active === 'on' ? '●' : bot.active === 'off' ? '○' : '◌'
  const off = bot.active === 'off'
  const parts: Part[] = [{ text: `${mark} ${bot.bot}`, color: off ? 'subtle' : undefined }]
  const review = bot.review
  if (review === undefined) return parts
  const color = off ? 'subtle' : tone(review.state, review.findings.open)
  parts.push({ text: last(review.state, review.findings.open), color })
  if (off) return parts
  const { rounds, findings } = review
  const total = ROUND.reduce((sum, key) => sum + rounds[key], 0)
  const details = [plural(total, 'review')]
  if (rounds.pending > 0) details.push(`${rounds.pending} pending`)
  if (findings.total > 0) details.push(`${plural(findings.total, 'finding')}, ${findings.open} open`)
  parts.push({ text: details.join(' · '), color: 'subtle' })

  return parts
}

