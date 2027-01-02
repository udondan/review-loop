'use strict'
// The details of the pull request chosen, in three tabs.

const TABS = [['checks', 'Checks'], ['findings', 'Findings'], ['bots', 'Bots']]

function tabBar() {
  const bar = el('div', 'tabs')
  bar.setAttribute('role', 'tablist')
  TABS.forEach(([tab, label], at) => {
    const counts = data.tabs[tab]
    const on = tab === data.tab
    const b = button(`tab${on ? ' on' : ''}`, counts.map(c => `${c.n} ${c.word}`).join(', '), { do: 'tab', tab }, label,
      ...counts.map(c => el('span', `dot ${c.tone}`, String(c.n))))
    b.setAttribute('role', 'tab')
    b.setAttribute('aria-selected', String(on))
    b.setAttribute('aria-controls', 'panel')
    b.setAttribute('aria-label', [label, ...counts.map(c => `${c.n} ${c.word}`)].join(', '))
    // One stop for the Tab key; the arrows go on from there.
    b.tabIndex = on ? 0 : -1
    b.onkeydown = e => {
      const step = { ArrowRight: 1, ArrowLeft: -1 }[e.key]
      if (!step) return
      e.preventDefault()
      const message = { do: 'tab', tab: TABS[(at + step + TABS.length) % TABS.length][0] }
      focusNext = JSON.stringify(message)
      api.postMessage(message)
    }
    bar.append(b)
  })
  return bar
}

const LINE = {
  checks: (k, i, pr) =>
    button(`line ${k.tone}`, k.url ? 'Open the run' : '', { do: 'check', pr, i }, el('span', 'word', k.word), el('span', 'text', k.text)),
  // What it says and who raised it open its page, its place opens the file.
  findings: (f, i, pr) => {
    const page = (cls, text) => button(cls, 'Open the finding on GitHub', { do: 'page', pr, i, at: cls }, text)
    const body = el('span', 'body')
    if (f.text) body.append(page('say', f.text))
    const at = el('span', 'at')
    at.append(page('bot', f.who), f.path ? button('file', 'Open the file', { do: 'finding', pr, i }, cutStart(f.place)) : page('file', f.place))
    body.append(at)
    if (f.note) body.append(el('span', 'note', f.note))
    const line = el('div', `line ${f.tone}`)
    line.append(el('span', 'word', f.word), body)
    return line
  },
}

const ORIGIN = {
  label: 'A label of the pull request switches it',
  local: 'Chosen for this checkout',
  user: 'From your configuration',
  repo: 'From the configuration of the repository',
}

// The bots of a pull request, which a press switches for it alone, or, with
// `pr` null, of the checkout.
class BotList {
  constructor(groups, pr, redraw) {
    Object.assign(this, { groups, pr, redraw })
  }

  isBusy(name) { return data.busy !== null && data.busy.pr === this.pr && data.busy.bot === name }

  // One switch at a time.
  press(cls, text, tip, message) {
    const b = button(cls, tip, { ...message, pr: this.pr }, text)
    b.disabled = data.busy !== null
    return b
  }

  row(b) {
    const busy = this.isBusy(b.who)
    const line = el('div', `line bot-row ${busy ? 'off' : b.tone}`)
    const say = el('span', 'say', b.who)
    if (b.origin) say.append(el('span', 'origin', b.origin, ORIGIN[b.origin]))
    const body = el('span', 'body')
    body.append(say, el('span', 'note', b.note))
    line.append(el('span', 'word', busy ? 'switching…' : b.word), body)
    if (this.groups.switches) line.append(this.switch(b))
    return line
  }

  switch(b) {
    const verb = b.on ? 'Turn off' : 'Turn on'
    const reach = this.pr === null ? 'for this checkout' : `for ${this.pr} alone, with a label on GitHub`
    return this.press('press', verb, `${verb} ${b.who} ${reach}`, { do: 'switch', bot: b.who })
  }

  local() {
    const head = el('p', 'more', 'Chosen for this checkout only ')
    head.append(this.press('link', '↺ reset', 'Remove the choice, so your configuration counts again', { do: 'reset' }))
    return head
  }

  // Those that are off: how many, and unfolded, each that reviewed and the names of the rest.
  off() {
    const { off, quiet } = this.groups
    const head = el('p', '')
    head.append(fold('off', `off (${off.length + quiet.length})`, this.redraw))
    if (!folds.off) return [head]
    const names = el('div', 'quiet')
    names.append(...quiet.map(name =>
      this.press('press', this.isBusy(name) ? `${name} switching…` : `+ ${name}`, `Turn on ${name}`, { do: 'switch', bot: name })))
    return [head, ...off.map(b => this.row(b)), names]
  }

  draw() {
    const { warnings, local, rows, off, quiet } = this.groups
    return [
      ...warnings.map(w => el('p', 'paused', `⚠ ${w}`)),
      ...(local ? [this.local()] : []),
      ...rows.map(b => this.row(b)),
      ...(off.length + quiet.length > 0 ? this.off() : []),
      ...(data.failed ? [el('p', 'error', data.failed)] : []),
    ]
  }
}

const NONE = { checks: 'No checks', findings: 'No findings', bots: 'No bots' }

function panel(c, redraw) {
  const { rows, sum, error, more } = data.details[data.tab]
  const reading = sum === 'reading…'
  const box = el('div', 'panel')
  box.id = 'panel'
  box.setAttribute('role', 'tabpanel')
  if (error) box.append(el('p', 'error', error))
  if (data.tab !== 'bots') box.append(...rows.map((row, i) => LINE[data.tab](row, i, c.pr)))
  else if (!reading) box.append(...new BotList(data.details.bots, c.pr, redraw).draw())
  if (reading) box.append(el('p', 'more', sum))
  else if (rows.length === 0 && !error) box.append(el('p', 'more', NONE[data.tab]))
  if (more) box.append(el('p', 'more', more))
  return box
}

function details(c, redraw) {
  const box = el('aside', 'details')
  box.append(el('h2', '', `${c.name} ${c.title}`), tabBar(), panel(c, redraw))
  return box
}
