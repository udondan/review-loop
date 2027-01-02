'use strict'
// Draws the page anew for each state the overview sends.

const app = document.getElementById('app')
const WIDE = 720
let wide = false

// The signs and words of the legend in the Claude pane, in its order, then what
// only this page shows.
const LEGEND = [
  ['failed', '', 'failed, open'], ['waiting', '', 'running, waiting'], ['ready', '', 'passed, fixed'], ['off', '', 'rejected, unknown'],
  ['', '✓', 'done, passed'], ['', '✗', 'findings, failed'], ['', '⏳', 'waiting, running'], ['', '👀', 'reviewing'], ['', '?', 'unknown'],
  ['', '⏸', 'over quota'], ['', '❗', 'failed'], ['', '🚫', 'declined'],
  ['', '💥', 'conflict with its base'], ['', '⏬', 'behind its base'], ['', '💬', 'open threads of people'],
  ['', '⌥', 'worktree'], ['', '◦', 'agent session, idle'], ['busy', '', 'agent session, working right now'],
]

function footer() {
  const foot = el('footer', 'more')
  const line = el('div', 'foot')
  line.append(el('span', data.versions.differ ? 'error' : '', data.versions.text), fold('legend', 'legend', draw))
  foot.append(line)
  if (!folds.legend) return foot
  const table = el('div', 'legend')
  for (const [cls, sign, text] of LEGEND) table.append(el('span', cls && cls !== 'busy' ? `dot ${cls}` : cls, sign), el('span', '', text))
  foot.append(table)
  return foot
}

const TOTALS = [['failed', 'need attention'], ['waiting', 'waiting'], ['ready', 'ready'], ['unknown', 'not readable']]

function totals() {
  const line = el('div', 'totals')
  for (const [name, word] of TOTALS.filter(([name]) => name !== 'unknown' || data.totals.unknown > 0)) {
    const one = el('span', data.totals[name] > 0 ? name : 'off')
    one.append(el('b', '', String(data.totals[name])), word)
    line.append(one)
  }
  return line
}

function banner() {
  const line = el('div', 'banner', 'Sample data, no real pull requests ')
  line.append(button('link', '', { do: 'sample' }, 'Show the real ones'))
  return line
}

// Without a pull request: why, and the bots of the checkout.
function empty() {
  const text = data.found ? 'No worktree of this window has an open pull request, and no session works on one.' : 'Looking for pull requests…'
  const parts = [el('p', 'more', text)]
  if (data.plain) {
    const box = el('div', 'panel')
    box.append(el('p', '', 'Bots of this checkout'), ...new BotList(data.plain, null, draw).draw())
    parts.push(box)
  }
  return [...parts, button('link', '', { do: 'sample' }, 'Show sample data')]
}

// All pull requests, and, where the page is narrow, the details below them.
function list(chosen) {
  const box = el('div', 'list')
  if (data.sample) box.append(banner())
  if (chosen) box.append(totals())
  if (data.paused) box.append(el('div', 'paused', data.paused))
  box.append(...(chosen ? data.cards.map(card) : empty()))
  if (chosen && !wide) box.append(details(chosen, draw))
  box.append(footer())
  return box
}

// Where the page is wide, the details beside the list, scrolled as before.
function beside(chosen) {
  const before = app.querySelector('.beside')
  const side = details(chosen, draw)
  side.classList.add('beside')
  side.dataset.shows = chosen.pr + data.tab
  const top = before?.dataset.shows === side.dataset.shows ? before.scrollTop : 0
  return { side, top }
}

function draw() {
  if (data === null) return
  const key = focusNext ?? document.activeElement?.dataset?.key
  focusNext = null
  const top = scrollY
  wide = app.clientWidth >= WIDE
  const chosen = data.cards.find(c => c.pr === data.selected)
  const more = wide && chosen ? beside(chosen) : null
  app.replaceChildren(list(chosen), ...(more ? [more.side] : []))
  app.classList.toggle('split', wide)
  if (more) more.side.scrollTop = more.top
  scrollTo(0, top)
  if (key) [...document.querySelectorAll('[data-key]')].find(e => e.dataset.key === key)?.focus({ preventScroll: true })
}

addEventListener('message', e => {
  data = e.data
  draw()
})
new ResizeObserver(() => { if (app.clientWidth >= WIDE !== wide) draw() }).observe(app)
api.postMessage({ do: 'hello' })
