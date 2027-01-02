'use strict'
// The details of a pull request in three tabs, and how its bots are switched.

const { SAY, plural, place, tone, openOf } = require('./state')

/** What a finding says, in its first line without markup. */
function headline(text) {
  const line = (text ?? '').split('\n')
    .map(l => l.replace(/<[^>]*>/g, '').replace(/!\[[^\]]*\]\([^)]*\)/g, '').replace(/\[([^\]]*)\]\([^)]*\)/g, '$1').replace(/[*`#]+|^>\s*/g, '').trim())
    .find(l => l !== '') ?? ''
  return line.length > 160 ? `${line.slice(0, 159)}…` : line
}

function checkRows(ready) {
  const rank = { failure: ['failed', 'failed'], pending: ['waiting', 'running'], success: ['ready', 'passed'] }
  const order = ['failed', 'waiting', 'ready']
  return [...ready.checks, ...(ready.passed ?? [])].filter(c => !c.skipped)
    .map(c => ({ tone: rank[c.state][0], word: rank[c.state][1], text: c.name, url: c.url ?? null, path: null }))
    .sort((a, b) => order.indexOf(a.tone) - order.indexOf(b.tone))
}

/** Open findings, open threads the report lacks, then the recorded ones with their repeats counted. */
function findingRows(report, threads = []) {
  const found = report?.open ?? []
  const known = new Set(found.flatMap(f => [String(f.id), f.url]))
  const open = [...found, ...threads.filter(t => !known.has(String(t.id)) && !known.has(t.url))]
  const entries = report?.entries ?? []
  const ids = new Set(entries.map(e => e.id))
  const isRepeat = e => e.same_as != null && ids.has(e.same_as)
  const where = f => ({ who: f.bot ?? f.author ?? '?', place: place(f), path: f.path ?? null, line: f.line ?? null, url: f.url ?? null })
  return [
    ...open.map(f => ({ ...where(f), tone: 'failed', word: 'open', text: headline(f.finding), note: '' })),
    ...entries.filter(e => !isRepeat(e)).map(e => {
      const times = entries.filter(o => isRepeat(o) && o.same_as === e.id).length
      const fixed = e.kind === 'fixed'
      const note = [e.rule ? `rule ${e.rule}` : e.reason, times > 0 && `came back ${times}×`].filter(Boolean).join(' · ')
      return { ...where(e), tone: fixed ? 'ready' : 'off', word: fixed ? `fixed ${(e.fixed_sha ?? '').slice(0, 7)}`.trim() : 'rejected', text: headline(e.finding), note }
    }),
  ]
}

const ENDS = { clean: 'clean', findings: 'with findings', quota: 'over quota', error: 'failed', declined: 'declined' }

/** A bot with how it reviewed: its state, its rounds, and where its being on or off comes from. */
function botRow(b, source) {
  const v = b.review
  const on = b.active !== 'off'
  const base = { who: b.bot, on, origin: b.label ? 'label' : source === 'default' ? '' : source }
  if (!v) return { ...base, tone: 'off', word: on ? 'on' : 'off', note: 'no review yet' }
  const ends = Object.entries(ENDS).filter(([k]) => (v.rounds[k] ?? 0) > 0)
  const open = v.findings.open
  const word = v.state === 'clean' ? 'clean' : v.state === 'findings' ? (open > 0 ? `${open} open` : 'resolved') : SAY[v.state] ?? v.state
  const total = ends.reduce((sum, [k]) => sum + v.rounds[k], 0)
  const note = [
    `${plural(total, 'review')}${total > 0 ? `: ${ends.map(([k, w]) => `${v.rounds[k]} ${w}`).join(', ')}` : ''}`,
    v.rounds.pending > 0 && `${v.rounds.pending} pending`,
    v.findings.total > 0 && `${plural(v.findings.total, 'finding')}, ${open} open`,
  ].filter(Boolean).join(' · ')
  return { ...base, tone: on ? tone(v.state, open) : 'off', word, note }
}

/**
 * The bots of a list: those on, those off that reviewed, and the names of
 * those off that never did. Of a pull request that ended, only those on, and
 * none can be switched.
 */
function botGroups(list, ended = false) {
  const bots = list?.bots ?? []
  const off = ended ? [] : bots.filter(b => b.active === 'off')
  return {
    rows: bots.filter(b => b.active !== 'off').map(b => botRow(b, list.source)),
    off: off.filter(b => b.review).map(b => botRow(b, list.source)),
    quiet: off.filter(b => !b.review).map(b => b.bot),
    switches: !ended,
    local: !ended && list?.source === 'local',
    warnings: [...(list?.warnings ?? []), list?.warning].filter(Boolean),
  }
}

/**
 * The arguments of rlp that switch a bot for the checkout. While no list
 * chooses the bots, rlp starts one from the required bots alone: turning off
 * one that is on by itself names the others instead, so they stay on.
 */
function switchArgs(bot, list, verb) {
  const others = list.bots.filter(o => o.bot !== bot.bot && o.active !== 'off').map(o => o.bot)
  return verb === 'on' || bot.active !== 'auto' || others.length === 0 ? [verb, '--local', bot.bot] : ['on', '--local', ...others]
}

/** A list with one bot switched, before rlp is asked anew. */
const flipped = (list, name, verb) => ({ ...list, bots: list.bots.map(b => (b.bot === name ? { ...b, active: verb } : b)) })

/** How long ended pull requests stay, in ms, as the setting says: minutes, or until they are removed. */
const keepOf = setting => (/^\d+$/.test(String(setting ?? '').trim()) ? Number(setting) * 60_000 : Infinity)

/** All of a pull request in three sections; each tells while it is read and why it could not be. */
function details(entry) {
  const r = entry?.ready
  const reading = { rows: [], sum: 'reading…', error: null }
  if (!r) {
    const all = entry?.error ? { rows: [], sum: '', error: entry.error } : reading
    return { checks: all, findings: all, bots: { ...botGroups(null), ...all } }
  }
  const checks = checkRows(r)
  const count = (rows, t, word) => rows.filter(c => c.tone === t).length > 0 && `${rows.filter(c => c.tone === t).length} ${word}`
  const skipped = (r.passed ?? []).filter(c => c.skipped).length
  const join = parts => parts.filter(Boolean).join(', ') || 'none'
  const section = (value, error, rows, sum) => {
    if (value == null && error == null) return { ...reading, rows }
    return { rows, sum: value == null ? '' : sum, error: error ?? null }
  }
  const findings = findingRows(entry.report, r.open_threads)
  const bots = botGroups(entry.list, r.closed)
  return {
    checks: { rows: checks, error: null, more: skipped > 0 ? `${skipped} skipped` : null, sum: join([count(checks, 'failed', 'failed'), count(checks, 'waiting', 'running'), count(checks, 'ready', 'passed'), skipped > 0 && `${skipped} skipped`]) },
    findings: section(entry.report, entry.reportError, findings, join([count(findings, 'failed', 'open'), count(findings, 'ready', 'fixed'), count(findings, 'off', 'rejected')])),
    bots: { ...bots, ...section(entry.list, entry.listError, bots.rows, String(bots.rows.length)) },
  }
}

const TABS = ['checks', 'findings', 'bots']

/** What each tab holds, counted by color; a count of 0 is left out. */
function tabs(entry) {
  const r = entry?.ready
  const counted = (tones, words) => Object.entries(words).map(([t, word]) => ({ tone: t, n: tones.filter(o => o === t).length, word })).filter(c => c.n > 0)
  return {
    checks: counted(r ? checkRows(r).map(c => c.tone) : [], { failed: 'failed', waiting: 'running', ready: 'passed' }),
    findings: counted(r ? findingRows(entry.report, r.open_threads).map(f => f.tone) : [], { failed: 'open', ready: 'fixed', off: 'rejected' }),
    // The active bots, known before their rounds are read.
    bots: counted(r ? r.bots.map(b => (b.waived ? 'off' : tone(b.state, openOf(r, b.bot)))) : [], { failed: 'with open findings or failed', waiting: 'working', ready: 'done', off: 'declined or waived' }),
  }
}

/** The tab to show: the one chosen, else the one that tells what blocks the pull request or, once it ended, what was found. */
function tabOf(chosen, entry) {
  if (TABS.includes(chosen)) return chosen
  const r = entry?.ready
  if (r?.closed) return 'findings'
  if (r?.checks.some(c => c.state === 'failure')) return 'checks'
  return findingRows(entry?.report, r?.open_threads).some(f => f.tone === 'failed') ? 'findings' : 'bots'
}

/** Whether all of an ended pull request was read: nothing of it changes any more. */
const isComplete = entry => entry?.ready?.closed === true && entry.report != null && entry.list != null

/** Whether nothing of a pull request has to be read any more, also not after a reload. */
const isFinal = entry => isComplete(entry) && entry.ready.merged === true && !entry.ready.checks.some(c => c.state === 'pending')

module.exports = { headline, findingRows, botGroups, switchArgs, flipped, keepOf, details, tabs, tabOf, TABS, isComplete, isFinal }
