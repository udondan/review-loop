'use strict'
const test = require('node:test')
const assert = require('node:assert/strict')
const { execFileSync } = require('node:child_process')
const fs = require('node:fs')
const os = require('node:os')
const path = require('node:path')
const { calls, commands, context, panels, settings, surface, vscode } = require('./stub')
const { activate } = require('../extension')

// Fakes of rlp and gh, which answer from files and log how they are called.
const RLP = `#!${process.execPath}
const fs = require('node:fs'), dir = __dirname, args = process.argv.slice(2)
fs.appendFileSync(dir + '/log', args.join(' ') + '\\n')
if (args[0] === '--version') { console.log('rlp 9.9.9'); process.exit() }
const state = JSON.parse(fs.readFileSync(dir + '/state.json', 'utf8'))
if (args[0] === 'bots') {
  if (state.refuse) { console.error('rlp: no write access'); process.exit(2) }
  process.exit()
}
if (args[1] === 'recent') { console.log(state.recent.map(u => JSON.stringify(u)).join('\\n')); process.exit() }
console.log(JSON.stringify(args[1] === 'bots' ? state.bots : args[1] === 'report' ? state.report : state.ready))
`
const review = { state: 'findings', rounds: { clean: 0, findings: 1, quota: 0, error: 0, declined: 0, pending: 0 }, findings: { total: 1, open: 1 } }

function setup() {
  const dir = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), 'rlp-')))
  const at = name => path.join(dir, name)
  const app = at('app')
  fs.mkdirSync(app)
  const git = (...args) => execFileSync('git', ['-C', app, '-c', 'user.name=a', '-c', 'user.email=a@b', '-c', 'commit.gpgsign=false', '-c', 'core.hooksPath=/dev/null', ...args])
  git('init', '-q', '-b', 'topic')
  git('remote', 'add', 'origin', 'https://github.com/me/app.git')
  fs.writeFileSync(path.join(app, 'a.rs'), 'x\n')
  git('add', '.')
  git('commit', '-q', '-m', 'x')
  const state = {
    recent: [{ pr: 'me/app#7', directory: app, session: { agent: 'codex', id: 'thread-12345' }, at: new Date().toISOString() }],
    ready: { title: 'Topic', ready: false, closed: false, conflict: false, behind: false, checks: [{ name: 'lint', state: 'failure', url: 'https://ci' }], passed: [], bots: [{ bot: 'codex', state: 'findings' }], open_threads: [] },
    report: { open: [{ id: '1', bot: 'codex', path: 'a.rs', line: 1, url: 'https://finding', finding: '**Broken**' }], entries: [] },
    bots: { source: 'user', bots: [{ bot: 'codex', active: 'on', review }, { bot: 'gemini', active: 'off' }] },
  }
  const save = more => fs.writeFileSync(at('state.json'), JSON.stringify(Object.assign(state, more)))
  save()
  const program = (name, text) => fs.writeFileSync(at(name), text, { mode: 0o755 })
  program('rlp', RLP)
  const open = [{ number: 7, title: 'Topic', headRefName: 'topic', headRefOid: 'x', headRepositoryOwner: { login: 'Me' } }]
  program('gh', `#!/bin/sh\necho '${JSON.stringify(open)}'\n`)
  process.env.PATH = `${dir}:${process.env.PATH}`
  process.env.HOME = dir
  settings.rlpPath = at('rlp')
  vscode.workspace.workspaceFolders = [{ uri: vscode.Uri.file(app) }]
  return { dir, app, save, log: () => fs.readFileSync(at('log'), 'utf8'), stop: () => fs.rmSync(dir, { recursive: true }) }
}

async function until(done, what) {
  for (let i = 0; i < 400; i++) {
    if (done()) return
    await new Promise(r => setTimeout(r, 25))
  }
  assert.fail(`never: ${what}`)
}

/** Starts the extension with its view open. */
function start(dir, memory) {
  const given = context(path.join(dir, 'storage'), memory)
  activate(given)
  const page = surface()
  vscode.provider.resolveWebviewView(page)
  page.press({ do: 'hello' })
  return { page, stop: () => given.subscriptions.forEach(s => s.dispose()) }
}

test('shows a pull request with its session, details and bots, and acts on it', async () => {
  const at = setup()
  const memory = new Map()
  const { page, stop } = start(at.dir, memory)
  const pr = 'me/app#7'
  await until(() => page.last()?.details?.bots.rows.length === 1 && page.last().cards[0].trees.length === 1, 'details and the worktree')
  const state = page.last()
  const [card] = state.cards
  assert.deepEqual([card.name, card.state, card.title, state.selected, state.tab], ['#7', 'failed', 'Topic', pr, 'checks'])
  assert.deepEqual(card.sessions.map(s => s.text), ['codex thread-1'])
  assert.equal(state.details.findings.rows[0].text, 'Broken')
  assert.match(vscode.status.text, /\$\(error\) 1/)
  // The page gets no session ID to act on.
  assert.ok(!JSON.stringify(state).includes('thread-12345'))

  await page.press({ do: 'finding', pr, i: 0 })
  await until(() => calls.some(([name]) => name === 'document'), 'the file of a finding')
  assert.equal(calls.find(([name]) => name === 'document')[1].path, path.join(at.app, 'a.rs'))
  for (const message of [{ do: 'check', pr, i: 0 }, { do: 'page', pr, i: 0 }, { do: 'pr', pr }, { do: 'session', pr, i: 0 }, { do: 'tree', pr, i: 0 }]) page.press(message)
  await until(() => calls.some(([name]) => name === 'command'), 'the worktree')
  const opened = calls.filter(([name]) => name === 'open').map(([, uri]) => uri.text)
  assert.deepEqual(opened, ['https://ci', 'https://finding', 'https://github.com/me/app/pull/7'])
  assert.match(calls.find(([name]) => name === 'info')[1], /codex/)

  // What it does not know does nothing.
  const before = calls.length
  for (const message of [{ do: 'constructor', pr }, { do: 'pr', pr: 'x/y#1' }, { do: 'session', pr, i: 9 }, { do: 'finding', pr, i: 9 }, { do: 'page', pr, i: 9 }, { do: 'remove', pr }]) page.press(message)
  assert.equal(calls.length, before)
  assert.equal(page.last().cards.length, 1)

  page.press({ do: 'tab', tab: 'bots' })
  assert.equal(page.last().tab, 'bots')
  page.press({ do: 'switch', pr, bot: 'gemini' })
  assert.deepEqual(page.last().busy, { pr, bot: 'gemini' })
  page.press({ do: 'switch', pr, bot: 'codex' })
  await until(() => page.last().busy === null, 'the switch')
  at.save({ refuse: true })
  page.press({ do: 'switch', pr, bot: 'codex' })
  await until(() => page.last().failed !== null, 'the refusal')
  assert.equal(page.last().failed, 'rlp: no write access')
  assert.deepEqual(at.log().match(/^bots .*$/gm), [`bots on gemini --pr ${pr}`, `bots off codex --pr ${pr}`])
  stop()

  // After a reload, all of it shows before rlp answers, in the tab chosen.
  fs.writeFileSync(path.join(at.dir, 'rlp'), '#!/bin/sh\nsleep 1\n')
  const again = start(at.dir, memory)
  await until(() => again.page.last()?.cards.length === 1, 'the card after a reload')
  const first = again.page.last()
  assert.deepEqual([first.tab, first.cards[0].old, first.details.findings.rows.length], ['bots', true, 1])
  again.stop()
  at.stop()
})

test('a merged pull request stays until it is removed, or as long as set', async () => {
  const at = setup()
  at.save({ ready: { title: 'T', ready: false, closed: true, merged: true, conflict: false, behind: false, checks: [], bots: [], open_threads: [] } })
  const memory = new Map()
  const { page, stop } = start(at.dir, memory)
  await until(() => page.last()?.cards[0]?.state === 'merged', 'the merge')
  page.press({ do: 'remove', pr: 'me/app#7' })
  assert.equal(page.last().cards.length, 0)
  assert.equal(vscode.status.shown, false)
  stop()
  assert.deepEqual(memory.get('removed'), ['me/app#7'])

  settings.keepMerged = '0'
  const other = start(at.dir, new Map())
  await until(() => other.page.last()?.found, 'the search')
  assert.equal(other.page.last().cards.length, 0)
  other.stop()
  delete settings.keepMerged
  at.stop()
})

test('without a pull request, switches the bots of the checkout', async () => {
  const at = setup()
  fs.writeFileSync(path.join(at.dir, 'gh'), "#!/bin/sh\necho '[]'\n")
  at.save({ recent: [], bots: { source: 'local', bots: [{ bot: 'codex', active: 'on' }, { bot: 'gemini', active: 'off' }] } })
  const { page, stop } = start(at.dir)
  await until(() => page.last()?.plain, 'the bots')
  page.press({ do: 'switch', pr: null, bot: 'gemini' })
  await until(() => page.last().busy === null, 'the switch')
  page.press({ do: 'switch', pr: null, bot: '--evil' })
  await until(() => page.last().plain, 'the bots again')
  page.press({ do: 'reset', pr: null })
  await until(() => /^bots reset/m.test(at.log()), 'the reset')
  assert.deepEqual(at.log().match(/^bots .*$/gm), ['bots on --local gemini', 'bots reset --local'])
  stop()
  at.stop()
})

test('the sample data acts on itself alone', async () => {
  const at = setup()
  const { stop } = start(at.dir)
  commands['reviewLoop.openTab']()
  commands['reviewLoop.openTab']()
  assert.equal(panels.length, 1)
  const page = panels[0]
  page.press({ do: 'hello' })
  commands['reviewLoop.sample']()
  const { cards, selected } = page.last()
  assert.equal(cards.length, 12)
  const before = calls.length
  page.press({ do: 'switch', pr: selected, bot: 'gemini' })
  assert.ok(page.last().details.bots.rows.some(b => b.who === 'gemini'))
  page.press({ do: 'reset', pr: selected })
  assert.equal(page.last().details.bots.local, false)
  page.press({ do: 'pr', pr: selected })
  assert.deepEqual(calls.slice(before).map(([name]) => name), ['message'])
  page.press({ do: 'remove', pr: cards.at(-1).pr })
  assert.equal(page.last().cards.length, 11)
  commands['reviewLoop.sample']()
  assert.equal(page.last().sample, false)
  stop()
  at.stop()
})

test('shows what the plugin of Claude Code asks for, and notes its window', async () => {
  const at = setup()
  const { page, stop } = start(at.dir)
  const { folder } = require('../lib/requests')
  const note = path.join(folder(at.dir), String(process.pid))
  await until(() => page.last()?.cards.length === 1, 'the card')
  page.press({ do: 'sample' })
  const before = calls.length
  const ask = async text => {
    fs.writeFileSync(`${note}.open`, text)
    await until(() => !fs.existsSync(`${note}.open`), 'the request taken')
  }
  await ask('{"pr":"Me/App#7"}')
  await until(() => calls.length > before, 'the view')
  assert.deepEqual(calls.at(-1), ['command', 'reviewLoop.prs.focus'])
  assert.deepEqual([page.last().sample, page.last().selected], [false, 'me/app#7'])
  // One it can't show stays, and the plugin opens its own pane.
  fs.writeFileSync(`${note}.open`, '{"pr":"me/other#1"}')
  await new Promise(r => setTimeout(r, 500))
  assert.ok(fs.existsSync(`${note}.open`))
  fs.rmSync(`${note}.open`)
  assert.equal(calls.length, before + 1)
  await new Promise(r => setTimeout(r, 50))
  await ask('{"pr":"--evil"}')
  await until(() => calls.length > before + 1, 'the view again')
  assert.equal(page.last().selected, 'me/app#7')
  assert.ok(fs.existsSync(`${note}.json`))
  stop()
  assert.ok(!fs.existsSync(`${note}.json`))
  at.stop()
})

test('starts where it can take no requests', () => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'rlp-'))
  const file = path.join(dir, 'file')
  fs.writeFileSync(file, '')
  const { Requests } = require('../lib/requests')
  const said = []
  const requests = new Requests(() => {}, { dir: path.join(file, 'x'), log: line => said.push(line) })
  requests.dispose()
  assert.match(said.join(), /can't take requests/)
  fs.rmSync(dir, { recursive: true })
})
