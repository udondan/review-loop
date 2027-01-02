'use strict'
// A pull request in the list.

// Who works on it: the repository if it is another one, sessions, worktrees.
function whereLine(c) {
  const where = el('div', 'where')
  if (c.repo) where.append(el('span', '', c.repo))
  where.append(
    ...c.sessions.map((s, i) => button(s.busy ? 'busy' : '', `Session: ${s.tip}`, { do: 'session', pr: c.pr, i }, s.busy ? s.text : `◦ ${s.text}`)),
    ...c.trees.map((t, i) => button('', `Worktree ${t.tip}\nOpen in a new window`, { do: 'tree', pr: c.pr, i }, `⌥ ${t.text}`)))
  return where
}

// How it stands: its checks, what keeps it from a merge, its bots.
function badgeLine(c) {
  const badges = el('div', 'badges')
  if (c.checks.length > 0) {
    const checks = el('span', 'checks')
    checks.append(...c.checks.map(k => el('span', `dot ${k.tone}`, k.text, k.tip)))
    badges.append(checks)
  }
  badges.append(...[...c.merge, ...c.bots].map(b => el('span', `badge ${b.tone}`, b.text, b.tip)))
  if (c.error) badges.append(el('span', 'more', c.error))
  return badges
}

function signs(c) {
  const side = el('div', 'side')
  const sign = (text, tip, message) => {
    const b = button('out', tip, message, text)
    b.setAttribute('aria-label', `${tip}: ${c.name}`)
    side.append(b)
  }
  if (c.state === 'merged' || c.state === 'closed') sign('✕', 'Remove from the overview', { do: 'remove', pr: c.pr })
  sign('↗', 'Open on GitHub', { do: 'pr', pr: c.pr })
  return side
}

// Its number with its status below, beside them its title and who works on
// it, and in a line below, the badges.
function card(c) {
  const open = c.pr === data.selected
  const box = el('section', `card ${c.state}${open ? ' open' : ''}${c.old ? ' old' : ''}`)
  // A click anywhere on the card counts; the button is for the keyboard.
  box.onclick = () => { if (String(getSelection()) === '') api.postMessage({ do: 'select', pr: c.pr }) }
  const lead = el('div', 'lead')
  lead.append(el('span', 'no', c.name), el('span', 'status', c.status))
  const title = button('title', `${c.pr} ${c.title}`, { do: 'select', pr: c.pr }, c.title || c.pr)
  title.setAttribute('aria-pressed', String(open))
  const main = el('div', 'main')
  main.append(title, whereLine(c))
  box.append(lead, main, signs(c), badgeLine(c))
  return box
}
