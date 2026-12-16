import type { Bot, BotList, Entry, Readiness, Review } from '../types'

/** A run of text and its color, a theme key. */
export type Part = { text: string; color?: 'success' | 'warning' | 'error' | 'subtle' }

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
function tone(review: Review | undefined): Tone {
  if (review === undefined) return 'warning'
  if (review.state === 'findings') return review.findings.open > 0 ? 'error' : 'success'

  return TONE[review.state]
}

// A bot in the band: its state for the head, and its open findings.
export function brief(bot: Bot): Part {
  const review = bot.review
  if (review === undefined) return { text: `${bot.bot} …`, color: 'warning' }
  const mark = MARK[review.state]
  const open = review.findings.open > 0 ? ` ${review.findings.open} open` : ''

  return {
    text: `${bot.bot} ${mark === undefined ? '' : `${mark} `}${review.state}${open}`,
    color: tone(review),
  }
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

// The bots that count for a pull request: those on, and those that take
// part while none are chosen.
export function counted(list: BotList): Bot[] {
  return list.bots.filter(
    bot => bot.active === 'on' || (bot.active === 'auto' && bot.review !== undefined),
  )
}

// The line of a pull request in the band, after its name: its state, then
// the bots that count for it.
export function line(entry: Entry | undefined): Part[] {
  if (entry === undefined || (entry.list === null && entry.error === null)) return [{ text: '…' }]
  if (entry.list === null) return [{ text: entry.error ?? '', color: 'error' }]
  const head = entry.ready === null ? [] : status(entry.ready)
  const bots = counted(entry.list)

  return [...head, ...(bots.length > 0 ? bots.map(brief) : [{ text: 'no active bot', color: 'subtle' as const }])]
}

// The color of a pull request's name: green when ready, red when something
// failed, yellow while it waits.
export function prTone(entry: Entry | undefined): Tone {
  if (entry?.ready?.ready === true) return 'success'
  if (line(entry).some(part => part.color === 'error')) return 'error'

  return 'warning'
}

// The ends of a bot's review rounds, and how the pane names them.
const ROUND = [
  ['clean', 'clean'],
  ['findings', 'with findings'],
  ['quota', 'over quota'],
  ['error', 'failed'],
  ['declined', 'declined'],
] as const

// A bot in the pane: whether it is on, its state, its review rounds on the
// pull request and the findings it raised.
export function row(bot: Bot): Part[] {
  const mark = bot.active === 'on' ? '●' : bot.active === 'off' ? '○' : '◌'
  const off = bot.active === 'off'
  const parts: Part[] = [{ text: `${mark} ${bot.bot}`, color: off ? 'subtle' : undefined }]
  const review = bot.review
  if (review === undefined) return parts
  parts.push({ text: review.state, color: off ? 'subtle' : tone(review) })
  const { rounds, findings } = review
  const counts = ROUND.filter(([key]) => rounds[key] > 0).map(([key, name]) => `${rounds[key]} ${name}`)
  const total = ROUND.reduce((sum, [key]) => sum + rounds[key], 0)
  const details = [`${plural(total, 'review')}${counts.length > 0 ? `: ${counts.join(', ')}` : ''}`]
  if (rounds.pending > 0) details.push(`${rounds.pending} pending`)
  if (findings.total > 0) details.push(`${plural(findings.total, 'finding')} (${findings.open} open)`)
  parts.push({ text: details.join(' · '), color: 'subtle' })

  return parts
}

export const SOURCE: Record<BotList['source'], string> = {
  local: 'chosen for this checkout',
  user: 'chosen in your configuration',
  repo: 'chosen by the repository',
  default: 'none chosen: a bot counts if it takes part',
}
