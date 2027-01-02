'use strict'
const test = require('node:test')
const assert = require('node:assert/strict')
const fs = require('node:fs')
const os = require('node:os')
const path = require('node:path')
const { calls, commands, context, lines, on, panels, settings, surface, vscode } = require('./stub')
const { Core } = require('../lib/core')
const { activate } = require('../extension')

// A fake of `rlp overview`: notes how it was started and what it is told, and
// answers as the test wrote it into the file `answers`, by what it is asked.
const RLP = `#!${process.execPath}
const fs = require('node:fs'), dir = __dirname
const note = what => fs.appendFileSync(dir + '/log', JSON.stringify(what) + '\\n')
note({ args: process.argv.slice(2) })
require('node:readline').createInterface({ input: process.stdin }).on('line', line => {
  const message = JSON.parse(line)
  note(message)
  const answers = JSON.parse(fs.readFileSync(dir + '/answers', 'utf8'))
  for (const answer of answers[message.do] ?? []) console.log(typeof answer === 'string' ? answer : JSON.stringify(answer))
  if (answers.end === message.do) { console.error('rlp: warning: w'); console.error('rlp: boom'); process.exit(2) }
})
`
const PR = 'me/app#7'
const state = more => ({
  cards: [{ pr: PR, state: 'failed', name: '#7', title: 'T', checks: [], merge: [], bots: [], trees: [], sessions: [] }],
  totals: { failed: 1, waiting: 0, ready: 0, unknown: 0 }, sample: false, found: true, ...more,
})

async function until(done, what) {
  for (let i = 0; i < 400; i++) {
    if (done()) return
    await new Promise(r => setTimeout(r, 25))
  }
  assert.fail(`never: ${what}`)
}

function setup() {
  const dir = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), 'rlp-')))
  const at = name => path.join(dir, name)
  const save = answers => fs.writeFileSync(at('answers'), JSON.stringify({ window: [{ state: state() }], ...answers }))
  save()
  fs.writeFileSync(at('log'), '')
  fs.writeFileSync(at('rlp'), RLP, { mode: 0o755 })
  process.env.HOME = dir
  settings.rlpPath = at('rlp')
  settings.keepMerged = 'manual'
  vscode.workspace.workspaceFolders = [{ uri: vscode.Uri.file(dir) }, { uri: { scheme: 'vscode-remote', fsPath: '/x' } }]
  const log = () => fs.readFileSync(at('log'), 'utf8').split('\n').filter(Boolean).map(l => JSON.parse(l))
  return { dir, at, save, log, told: what => log().filter(m => m.do === what), stop: () => fs.rmSync(dir, { recursive: true }) }
}

/** Starts the extension with its view open. */
function start(dir, memory) {
  const given = { ...context(dir, memory), extensionUri: vscode.Uri.file(dir) }
  activate(given)
  const page = surface()
  vscode.provider.resolveWebviewView(page)
  return { page, stop: () => given.subscriptions.forEach(s => s.dispose()) }
}

test('tells rlp what the window is, and shows what it says', async () => {
  const at = setup()
  fs.mkdirSync(at.at('global/pulls'), { recursive: true })
  const { page, stop } = start(at.dir, new Map(Object.entries({ tab: 'bots', removed: [PR], ended: { [PR]: 1 }, open: {} })))
  await until(() => page.last()?.cards.length === 1 && at.told('look').length === 2, 'the card')
  assert.deepEqual(at.log()[0].args, ['overview', '--memory', at.at('window/overview.json')])
  const { version } = require('../package.json')
  assert.deepEqual(at.log()[1], { do: 'window', folders: [at.dir], keep_merged: 'manual', version, pid: process.pid })
  assert.equal(vscode.status.text, '$(git-pull-request) $(error) 1')
  // What an earlier version kept, and what it read.
  assert.deepEqual(JSON.parse(fs.readFileSync(at.at('window/overview.json'), 'utf8')), { tab: 'bots', removed: [PR], ended: { [PR]: 1 } })
  assert.ok(!fs.existsSync(at.at('global/pulls')))

  // A page that opens later gets the state at once.
  const before = page.sent.length
  page.press({ do: 'hello' })
  assert.equal(page.sent.length, before + 1)
  page.press({ do: 'select', pr: PR })
  // Only what its buttons ask for reaches rlp.
  for (const what of ['window', 'show', 'constructor']) page.press({ do: what, pr: PR })
  commands['reviewLoop.refresh']()
  commands['reviewLoop.sample']()
  await until(() => at.told('sample').length === 1, 'the sample data')
  assert.deepEqual(at.log().slice(4), [{ do: 'select', pr: PR }, { do: 'refresh' }, { do: 'sample' }])

  // In sight only while the window has the focus and shows a page.
  const last = () => at.told('look').at(-1).looking
  assert.equal(last(), true)
  page.see(false)
  await until(() => !last(), 'out of sight')
  commands['reviewLoop.openTab']()
  commands['reviewLoop.openTab']()
  assert.equal(panels.length, 1)
  await until(last, 'the tab in sight')
  vscode.window.state.focused = false
  on.focus()
  await until(() => !last(), 'another window')
  vscode.window.state.focused = true
  on.focus()
  await until(last, 'this window again')
  panels[0].close()
  await until(() => !last(), 'the tab closed')

  settings.keepMerged = '5'
  on.settings({ affectsConfiguration: name => name === 'reviewLoop.keepMerged' })
  await until(() => at.told('window').at(-1).keep_merged === '5', 'the setting')
  vscode.workspace.workspaceFolders = []
  on.folders()
  await until(() => at.told('window').at(-1).folders.length === 0, 'the folders')
  on.settings({ affectsConfiguration: name => name === 'reviewLoop.rlpPath' })
  await until(() => at.log().filter(m => m.args).length === 2, 'the start of the other rlp')
  stop()
  at.stop()
})

test('opens what rlp names', async () => {
  const at = setup()
  const shown = []
  vscode.window.terminals = [{ processId: Promise.resolve(3) }, { processId: Promise.resolve(5), show: () => shown.push(5) }]
  const session = more => ({ open: { what: 'session', id: 'a b', cwd: '/w', pids: [9, 5], ...more } })
  at.save({ pr: [
    { open: { what: 'page', url: 'https://x' } }, { open: { what: 'file', path: '/w/a.rs', line: 3 } }, { open: { what: 'tree', path: '/w' } },
    session({ place: null }), session({ place: 'terminal' }), session({ place: 'terminal', pids: [] }), { open: { what: 'sample' } }, { open: { what: 'new' } },
    { log: 'a line' }, 'no JSON',
  ] })
  const { page, stop } = start(at.dir)
  await until(() => page.last(), 'the card')
  const before = calls.length
  page.press({ do: 'pr', pr: PR })
  await until(() => lines.some(l => l.includes("can't take what rlp wrote")) && calls.length >= before + 6 && shown.length === 1, 'all of it')
  const got = calls.slice(before)
  const of = name => got.filter(c => c[0] === name)
  assert.deepEqual(of('open').map(([, uri]) => uri.text ?? uri.query), ['https://x', 'session=a%20b'])
  assert.deepEqual([of('document')[0][1].path, of('document')[0][2].selection.at], ['/w/a.rs', [2, 0, 2, 0]])
  assert.deepEqual(of('command')[0].slice(1, 2), ['vscode.openFolder'])
  assert.match(of('info')[0][1], /terminal.*\/w/)
  assert.equal(of('message').length, 1)
  assert.ok(lines.some(l => l.endsWith(' a line')))

  // What VS Code can't open.
  const { showTextDocument } = vscode.window
  vscode.window.showTextDocument = () => Promise.reject(new Error('it is binary'))
  at.save({ finding: [{ open: { what: 'file', path: '/w/a.png', line: 1 } }] })
  page.press({ do: 'finding', pr: PR, i: 0 })
  await until(() => calls.some(c => c[0] === 'error' && /it is binary/.test(c[1])), 'the failure')
  vscode.window.showTextDocument = showTextDocument
  vscode.window.terminals = []
  stop()
  at.stop()
})

test('says why rlp does not run, and starts it again', async () => {
  const at = setup()
  at.save({ end: 'refresh' })
  const { page, stop } = start(at.dir)
  await until(() => page.last()?.cards.length === 1, 'the card')
  commands['reviewLoop.refresh']()
  await until(() => page.last().cards.length === 0, 'the end')
  assert.match(page.last().paused, /does not run: rlp: boom/)
  assert.equal(vscode.status.shown, false)
  stop()

  settings.rlpPath = at.at('gone')
  const other = start(at.dir)
  await until(() => /ENOENT/.test(other.page.last()?.paused), 'the missing program')
  other.stop()

  // An rlp that ends at once without a word.
  const why = []
  let starts = 0
  const core = new Core({
    command: () => ({ program: process.execPath, args: ['-e', ''], cwd: at.dir }), started: () => { starts++ },
    told: () => {}, failed: reason => why.push(reason), log: () => {}, again: 10,
  })
  core.start()
  await until(() => starts > 1, 'another start')
  core.stop()
  assert.equal(why[0], 'it ended with 0')
  assert.equal(core.say({}), false)
  at.stop()
})

test('shows what the plugin of Claude Code asks for, and notes its window', async () => {
  const at = setup()
  at.save({ find: [{ found: { pr: 'Me/App#7', name: PR } }, { found: { pr: 'me/other#1', name: null } }] })
  const { page, stop } = start(at.dir)
  const { folder } = require('../lib/requests')
  const note = path.join(folder(at.dir), String(process.pid))
  await until(() => page.last()?.cards.length === 1, 'the card')
  const before = calls.length
  const ask = async text => {
    fs.writeFileSync(`${note}.open`, text)
    await until(() => !fs.existsSync(`${note}.open`), 'the request taken')
  }
  await ask('{"pr":"Me/App#7"}')
  await until(() => at.told('show').length === 1, 'the pull request')
  assert.deepEqual(at.told('show')[0].pr, PR)
  assert.deepEqual(calls.slice(before), [['command', 'reviewLoop.prs.focus']])
  // One it can't show stays, and the plugin opens its own pane.
  fs.writeFileSync(`${note}.open`, '{"pr":"me/other#1"}')
  await until(() => at.told('find').length === 2, 'the search')
  await new Promise(r => setTimeout(r, 300))
  assert.ok(fs.existsSync(`${note}.open`))
  fs.rmSync(`${note}.open`)
  await new Promise(r => setTimeout(r, 50))
  await ask('{"pr":"--evil"}')
  await until(() => calls.length === before + 2, 'the view again')
  assert.equal(at.told('show').length, 1)
  assert.ok(fs.existsSync(`${note}.json`))
  stop()
  assert.ok(!fs.existsSync(`${note}.json`))
  at.stop()
})

test('works where it can keep nothing and take no requests', async () => {
  const at = setup()
  const file = at.at('file')
  fs.writeFileSync(file, '')
  const { Requests } = require('../lib/requests')
  const said = []
  const requests = new Requests(() => {}, { dir: path.join(file, 'x'), log: line => said.push(line) })
  requests.dispose()
  assert.match(said.join(), /can't take requests/)

  const given = { ...context(at.dir), extensionUri: vscode.Uri.file(at.dir), storageUri: vscode.Uri.file(path.join(file, 'x')) }
  activate(given)
  await until(() => at.log().length > 0, 'the start')
  assert.deepEqual(at.log()[0].args, ['overview'])
  given.subscriptions.forEach(s => s.dispose())
  const without = { ...given, subscriptions: [], storageUri: undefined }
  activate(without)
  await until(() => at.log().filter(m => m.args).length === 2, 'the start without a workspace')
  without.subscriptions.forEach(s => s.dispose())
  at.stop()
})
