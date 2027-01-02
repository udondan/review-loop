'use strict'
// How a pull request stands, from the JSON of `rlp ready`, and its card.

const path = require('node:path')

const plural = (n, one) => `${n} ${n === 1 ? one : `${one}s`}`
const MARK = { waiting: '⏳', reviewing: '👀', unknown: '?', quota: '⏸', error: '❗', declined: '🚫' }
const SAY = { waiting: 'waiting', reviewing: 'reviewing', unknown: 'unknown', quota: 'over quota', error: 'failed', declined: 'declined' }

function sign(state, open) {
  if (state === 'findings' || state === 'clean') return open > 0 ? '✗' : '✓'
  return MARK[state] ?? state
}

function tone(state, open) {
  if (state === 'findings' || state === 'clean') return open > 0 ? 'failed' : 'ready'
  if (state === 'quota' || state === 'error') return 'failed'
  return state === 'waiting' || state === 'reviewing' ? 'waiting' : 'off'
}

const openOf = (ready, bot) => ready.open_threads.filter(t => t.bot === bot).length
const people = ready => ready.open_threads.filter(t => !ready.bots.some(b => b.bot === t.bot)).length

/** loading, unknown (could not be read), merged, closed, ready, failed or waiting. */
function stateOf(entry) {
  if (!entry || (!entry.ready && !entry.error)) return 'loading'
  const r = entry.ready
  if (!r) return 'unknown'
  if (r.closed) return r.merged ? 'merged' : 'closed'
  if (r.ready) return 'ready'
  const failed = r.conflict || people(r) > 0 || r.checks.some(c => c.state === 'failure') ||
    r.bots.some(b => !b.waived && tone(b.state, openOf(r, b.bot)) === 'failed')
  return failed ? 'failed' : 'waiting'
}

const RANK = { failed: 0, unknown: 1, waiting: 2, loading: 3, ready: 4, closed: 5, merged: 6 }
const number = pr => Number(pr.split('#')[1])

/**
 * The rows in their order: what needs attention first, then the newest. A
 * merged or closed one stays only while a session works on it, or for a day.
 */
function ordered(rows, entries) {
  return rows
    .map(row => ({ ...row, state: stateOf(entries.get(row.pr)) }))
    .filter(row => (row.state !== 'merged' && row.state !== 'closed') || row.live)
    .sort((a, b) => RANK[a.state] - RANK[b.state] || number(b.pr) - number(a.pr))
}

function totals(rows) {
  const count = state => rows.filter(r => r.state === state).length
  return { failed: count('failed'), waiting: count('waiting'), ready: count('ready'), unknown: count('unknown') }
}

const place = f => (f.path == null ? 'conversation' : f.line == null ? f.path : `${f.path}:${f.line}`)

// A state in a word, for the place under the number.
const STATUS = { failed: 'blocked', waiting: 'waiting', ready: 'ready', merged: 'merged', closed: 'closed', unknown: 'error', loading: 'reading…' }

/** What a card shows: how it stands in a word, and badges that say why. */
function card(row, entry) {
  const state = row.state
  const r = entry?.ready
  const out = {
    pr: row.pr, state, old: entry?.old === true, title: r?.title ?? row.title ?? '', branch: row.branch,
    status: STATUS[state], checks: [], merge: [], bots: [],
    error: state === 'unknown' ? entry.error : null,
  }
  if (!r) return out
  if (r.closed) return out
  const failed = r.checks.filter(c => c.state === 'failure')
  const running = r.checks.filter(c => c.state === 'pending')
  const passed = (r.passed ?? []).filter(c => !c.skipped)
  out.checks = [['failed', failed], ['waiting', running], ['ready', passed]].filter(([, l]) => l.length > 0)
    .map(([tone, l]) => ({ tone, text: String(l.length), tip: `${l.length} ${{ failed: 'failed', waiting: 'running', ready: 'passed' }[tone]}${tone === 'ready' ? '' : `: ${l.map(c => c.name).join(', ')}`}` }))
  const threads = people(r)
  out.merge = [
    r.conflict && { text: '💥 conflict', tone: 'failed', tip: 'conflict with its base' },
    r.behind && { text: '⏬ behind', tone: 'waiting', tip: 'behind its base' },
    threads > 0 && { text: `💬 ${threads}`, tone: 'failed', tip: `${plural(threads, 'open thread')} of people` },
  ].filter(Boolean)
  out.bots = r.bots.map(b => {
    const open = openOf(r, b.bot)
    const streak = !b.ready && (b.needed ?? 0) > (b.passes ?? 0) && b.passes > 0 ? ` ${b.passes}/${b.needed}` : ''
    const say = b.state === 'clean' ? 'no findings' : b.state === 'findings' ? (open > 0 ? plural(open, 'open finding') : 'all findings resolved') : SAY[b.state] ?? b.state
    return {
      text: `${b.bot} ${sign(b.state, open)}${open > 0 ? ` ${open}` : ''}${streak}`,
      tone: b.waived ? 'off' : tone(b.state, open),
      tip: `${b.bot}: ${say}${b.waived ? ' (waived)' : ''}`,
    }
  })
  return out
}

/** The cards of the page. `where` tells where a session runs, `short` whether the number names the pull request. */
function cards(rows, entries, { short, where }) {
  return rows.map(row => ({
    ...card(row, entries.get(row.pr)),
    name: `#${row.pr.split('#')[1]}`,
    // Only one of another repository names it.
    repo: short(row.pr) ? null : row.pr.split('#')[0],
    trees: row.trees.map(t => ({ text: path.basename(t.path), tip: t.path, path: t.path })),
    sessions: row.sessions.filter(s => s.running).map(s =>
      ({ text: s.name ?? `${s.agent ?? 'claude'} ${s.id.slice(0, 8)}`, busy: s.status === 'busy', tip: [where(s), s.status, s.cwd].filter(Boolean).join(' · '), session: s })),
  }))
}

module.exports = { SAY, plural, place, tone, openOf, stateOf, ordered, totals, card, cards }
