'use strict'
const test = require('node:test')
const assert = require('node:assert/strict')
const fs = require('node:fs')
const os = require('node:os')
const path = require('node:path')
const m = { ...require('../lib/git'), ...require('../lib/window'), ...require('../lib/state'), ...require('../lib/details'), ...require('../lib/text') }
const { readClaude, run } = require('../lib/discover')
const { Reader } = require('../lib/read')
const { Cache } = require('../lib/cache')
const { readOld } = require('../lib/fresh')

const pr = (number, headRefName, login = 'me', headRefOid = `sha${number}`) =>
  ({ pr: `me/app#${number}`, number, title: `PR ${number}`, headRefName, headRefOid, headRepositoryOwner: { login } })
const tree = (p, branch, head = 'x', gone = false) => ({ path: p, branch, head, gone, bare: false })
const repo = (trees, prs, more = {}) => ({ root: '/app', trees, prs, remotes: { origin: 'me/app' }, push: {}, ...more })
const NOW = 1_800_000_000_000
const HOUR = 3_600_000
// Running sessions of Claude Code, and uses of rlp: [pull request, directory, session or null, hours ago, agent].
const work = (sessions, uses) => ({
  now: NOW,
  running: sessions && new Map(sessions.map(([id, cwd]) => [id, { id, cwd, name: id, pid: 1 }])),
  uses: uses.map(([pr, directory, id, hours = 0, agent = 'claude']) => ({ pr, directory, session: id && { agent, id }, at: NOW - hours * HOUR })),
})
const ready = more => ({ ready: false, closed: false, conflict: false, behind: false, bots: [], open_threads: [], checks: [], ...more })

test('parses worktrees, also detached, bare and removed ones', () => {
  const got = m.parseWorktrees('worktree /app\nHEAD a\nbranch refs/heads/feat/x\n\nworktree /b\nHEAD b\ndetached\n\nworktree /c\nbare\n\nworktree /d\nHEAD d\nbranch refs/heads/d\nprunable gitdir file points to non-existent location\n')
  assert.deepEqual(got.map(t => [t.path, t.branch, t.gone]), [['/app', 'feat/x', false], ['/b', null, false], ['/d', 'd', true]])
})

test('parses remotes of GitHub only', () => {
  const text = 'origin\tgit@github.com:Me/App.git (fetch)\nup\thttps://github.com/org/app (fetch)\nx\thttps://gitlab.com/a/b (fetch)\ny\thttps://notgithub.com/a/b (fetch)'
  assert.deepEqual(m.parseRemotes(text), { origin: 'me/app', up: 'org/app' })
})

test('two sessions and a worktree on one pull request make one row', () => {
  const rows = m.joined([repo([tree('/app', 'main'), tree('/app/.w/x', 'x')], [pr(1, 'x')])],
    work([['a', '/app'], ['b', '/app/.w/x/src']], [['me/app#1', '/app', 'a'], ['Me/App#1', '/app', 'b'], ['me/app#1', '/app/.w/x', 'b']]))
  assert.equal(rows.length, 1)
  assert.deepEqual(rows[0].sessions.map(s => s.tree.path), ['/app', '/app/.w/x'])
  assert.deepEqual([rows[0].trees.length, rows[0].open, rows[0].live, rows[0].title], [1, true, true, 'PR 1'])
  // rlp runs in the worktree, whose settings may differ.
  assert.deepEqual(rows[0].cwd, ['/app/.w/x', '/app'])
})

test('a session in the worktree of a pull request counts without a use, once', () => {
  const at = repo([tree('/app', 'main'), tree('/app/.w/x', 'x')], [pr(1, 'x')])
  const rows = m.joined([at], work([['a', '/app/.w/x'], ['b', '/app'], ['c', '/app/.w/x']], [['me/app#1', '/app', 'c']]))
  assert.deepEqual(rows[0].sessions.map(s => s.id), ['c', 'a'])
})

test('work of other projects stays out, another repository counts from a worktree of the window', () => {
  const rows = m.joined([repo([tree('/app', 'main')], [])], work([['a', '/other'], ['b', '/app'], ['c', '/app-two']],
    [['me/other#1', '/other', 'a'], ['me/lib#2', '/app', 'b'], ['me/two#3', '/app-two', 'c'], ['me/other#4', '/gone', null]]))
  assert.deepEqual(rows.map(r => r.pr), ['me/lib#2'])
})

test('a pull request is at work while its session runs, or for a day where nobody tells', () => {
  const at = [repo([tree('/app', 'main')], [])]
  const live = (sessions, ...use) => m.joined(at, work(sessions, [['me/app#1', '/app', ...use]]))[0].live
  assert.equal(live([['a', '/app']], 'a', 99), true)
  assert.equal(live([['b', '/']], 'a', 1), false)
  assert.equal(live(null, 'a', 1), true)
  assert.equal(live(null, 'a', 25), false)
  assert.equal(live([['a', '/app']], 't', 1, 'codex'), true)
  assert.equal(live([['a', '/app']], 't', 25, 'codex'), false)
  assert.equal(live([], null, 1), true)
  assert.equal(live([], null, 25), false)
})

test('a worktree without a pull request and a removed one add nothing', () => {
  assert.deepEqual(m.joined([repo([tree('/app', 'main'), tree('/gone', 'x', 'h', true)], [pr(1, 'x')])], work([], [])), [])
})

test("a fork's branch of the same name does not match, a detached head matches by commit", () => {
  const prs = [pr(1, 'x', 'stranger'), pr(2, 'y', 'me', 'abc')]
  assert.equal(m.prOfTree(tree('/app', 'x'), repo([], prs)), null)
  assert.equal(m.prOfTree(tree('/app', null, 'abc'), repo([], prs)).number, 2)
  const both = repo([], [pr(1, 'x', 'org')], { remotes: { origin: 'me/app', up: 'org/app' }, push: { x: 'origin' } })
  assert.equal(m.prOfTree(tree('/app', 'x'), both), null)
})

test('reads what rlp printed, and leaves out what it can not read', () => {
  const line = o => JSON.stringify({ pr: 'a/b#1', directory: '/x', session: null, at: '2027-01-01T00:00:00Z', ...o })
  const got = m.parseUses([line(), line({ pr: '--evil' }), line({ directory: 1 }), '{', 'null', ''].join('\n'))
  assert.deepEqual(got, [{ pr: 'a/b#1', directory: '/x', session: null, at: Date.parse('2027-01-01T00:00:00Z') }])
})

test('the sessions Claude Code notes: running ones only, none where it notes nothing', async () => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'rlp-'))
  assert.equal(await readClaude(new Map(), dir), null)
  fs.mkdirSync(path.join(dir, 'sessions'))
  const write = (pid, text) => fs.writeFileSync(path.join(dir, 'sessions', `${pid}.json`), text)
  write(1, JSON.stringify({ sessionId: 'a', cwd: dir, pid: 1, name: 'A', status: 'busy' }))
  write(2, JSON.stringify({ sessionId: 'b', cwd: dir, pid: 2 }))
  write(3, '{')
  const got = await readClaude(new Map([[1, 0]]), dir)
  assert.deepEqual([...got.values()].map(s => [s.id, s.name, s.status]), [['a', 'A', 'busy']])
  // Without a list of processes, nobody can tell which still run.
  assert.equal(await readClaude(null, dir), null)
  const { stdout } = await run('pwd', ['-P'], [path.join(dir, 'gone'), fs.realpathSync(dir)])
  assert.equal(stdout.trim(), fs.realpathSync(dir))
  fs.rmSync(dir, { recursive: true })
})

test('the versions differ only by what counts', () => {
  assert.deepEqual(m.versions('1.2.3', '1.2.3-dev'), { text: 'extension 1.2.3 · rlp 1.2.3-dev', differ: false })
  assert.equal(m.versions('1.2.3', '1.2.4').differ, true)
  assert.deepEqual(m.versions('1.2.3', null), { text: 'extension 1.2.3 · rlp ?', differ: true })
  assert.equal(m.versions('1.2.3', undefined).differ, false)
})

test('states, order and totals', () => {
  const entries = new Map([
    ['me/app#1', { ready: ready({ ready: true }) }],
    ['me/app#2', { ready: ready({ checks: [{ name: 'c', state: 'failure' }] }) }],
    ['me/app#3', { ready: ready({ bots: [{ bot: 'codex', state: 'waiting' }] }) }],
    ['me/app#4', { ready: ready({ closed: true, merged: true }) }],
    ['me/app#5', { ready: ready({ closed: true, merged: true }) }],
    ['me/app#6', { ready: null, error: 'boom' }],
  ])
  const rows = [1, 2, 3, 4, 5, 6, 7].map(n => ({ pr: `me/app#${n}`, live: n === 4 }))
  const got = m.ordered(rows, entries)
  assert.deepEqual(got.map(r => r.state), ['failed', 'unknown', 'waiting', 'loading', 'ready', 'merged'])
  assert.deepEqual(m.totals(got), { failed: 1, waiting: 1, ready: 1, unknown: 1 })
})

test('a card says how it stands', () => {
  const entry = { ready: ready({
    title: 'T', behind: true,
    checks: [{ name: 'lint', state: 'failure', url: 'u' }, { name: 'build', state: 'pending' }],
    passed: [{ name: 'a' }, { name: 'b', skipped: true }],
    bots: [{ bot: 'codex', state: 'findings' }, { bot: 'claude', state: 'clean', passes: 1, needed: 2 }, { bot: 'x', state: 'quota', waived: true }],
    open_threads: [{ bot: 'codex', path: 'a.rs', line: 3 }, { author: 'ann' }],
  }) }
  const got = m.card({ pr: 'me/app#1', state: 'failed' }, entry)
  assert.deepEqual(got.checks.map(c => c.tone + c.text), ['failed1', 'waiting1', 'ready1'])
  assert.deepEqual(got.merge.map(c => c.text), ['⏬ behind', '💬 1'])
  assert.deepEqual(got.bots.map(c => `${c.text} ${c.tone}`), ['codex ✗ 1 failed', 'claude ✓ 1/2 ready', 'x ⏸ off'])
  assert.equal(got.checks[0].tip, '1 failed: lint')
  const merge = (state, more) => m.card({ pr: 'me/app#1', state }, { ready: ready(more) }).merge.map(c => c.text)
  assert.deepEqual(merge('ready', { ready: true }), ['✓ ready'])
  assert.deepEqual(merge('merged', { closed: true, merged: true, checks: [{ name: 'c', state: 'failure' }] }), ['merged'])
  assert.deepEqual(merge('closed', { closed: true }), ['closed'])
  const [foreign] = m.cards([{ pr: 'me/lib#2', state: 'loading', trees: [], sessions: [] }], new Map(), { short: () => false, where: () => null })
  assert.equal(foreign.name, 'me/lib#2')
})

test('details: findings in order, threads once, repeats counted', () => {
  const entry = { ready: ready({ passed: [{ name: 'a', state: 'success' }, { name: 'b', state: 'success', skipped: true }], checks: [{ name: 'p', state: 'pending' }, { name: 'f', state: 'failure' }],
    open_threads: [{ id: 9, bot: 'codex', url: 'u9' }, { id: 10, author: 'ann', path: 'b.rs', url: 'u10' }] }),
  report: { open: [{ id: '9', bot: 'codex', path: 'a.rs', line: 3, url: 'u9' }], entries: [
    { id: '1', kind: 'rejected', bot: 'codex', reason: 'no', url: 'u1', finding: '**<sub>P1</sub> `x` breaks**\n\nlong' },
    { id: '2', kind: 'rejected', same_as: '1', url: 'u2' }, { id: '3', kind: 'fixed', bot: 'claude', fixed_sha: 'abcdef012', url: 'u3' }] } }
  const d = m.details(entry)
  assert.deepEqual(d.checks.rows.map(c => c.text), ['f', 'p', 'a'])
  assert.equal(d.checks.sum, '1 failed, 1 running, 1 passed, 1 skipped')
  assert.deepEqual(d.findings.rows.map(r => [r.who, r.place, r.word, r.text, r.note].join('|')),
    ['codex|a.rs:3|open||', 'ann|b.rs|open||', 'codex|conversation|rejected|P1 x breaks|no · came back 1×', 'claude|conversation|fixed abcdef0||'])
  assert.equal(d.findings.sum, '2 open, 1 fixed, 1 rejected')
  assert.equal(d.bots.sum, 'reading…')
})

test('details: bots with their rounds, and what could not be read', () => {
  const rounds = { clean: 1, findings: 2, quota: 0, error: 0, declined: 0, pending: 1 }
  const review = { state: 'findings', rounds, findings: { total: 5, open: 2 } }
  const list = { bots: [{ bot: 'codex', active: 'on', review }, { bot: 'old', active: 'off', review }, { bot: 'never', active: 'off' }, { bot: 'new', active: 'on' }] }
  const d = m.details({ ready: ready(), list, reportError: 'boom' })
  assert.deepEqual(d.bots.rows.map(r => `${r.who} ${r.word} ${r.note}`), ['codex 2 open 3 reviews: 1 clean, 2 with findings · 1 pending · 5 findings, 2 open', 'new on no review yet'])
  assert.deepEqual([d.bots.off.map(r => r.who), d.bots.quiet, d.bots.switches], [['old'], ['never'], true])
  const ended = m.details({ ready: ready({ closed: true }), list: { ...list, source: 'local' } }).bots
  assert.deepEqual([ended.off, ended.quiet, ended.switches, ended.local], [[], [], false, false])
  assert.equal(d.findings.error, 'boom')
  assert.equal(m.details({ ready: null, error: 'gone' }).checks.error, 'gone')
  assert.equal(m.details(undefined).bots.sum, 'reading…')
})

test('switching a bot of the checkout, and how long ended ones stay', () => {
  const list = { source: 'default', bots: [{ bot: 'a', active: 'auto' }, { bot: 'b', active: 'auto' }, { bot: 'c', active: 'off' }] }
  assert.deepEqual(m.switchArgs(list.bots[0], list, 'off'), ['on', '--local', 'b'])
  assert.deepEqual(m.switchArgs(list.bots[2], list, 'on'), ['on', '--local', 'c'])
  assert.deepEqual(m.switchArgs({ bot: 'a', active: 'on' }, list, 'off'), ['off', '--local', 'a'])
  assert.deepEqual(m.flipped(list, 'c', 'on').bots.map(b => b.active), ['auto', 'auto', 'on'])
  assert.deepEqual(['manual', '5', '0', undefined].map(m.keepOf), [Infinity, 300_000, 0, Infinity])
})

test('tabs: counts by color, and the first one tells what blocks', () => {
  const failed = { ready: ready({ checks: [{ name: 'f', state: 'failure' }, { name: 'p', state: 'pending' }], passed: [{ name: 'a', state: 'success' }, { name: 's', state: 'success', skipped: true }],
    bots: [{ bot: 'codex', state: 'findings' }, { bot: 'claude', state: 'clean' }, { bot: 'x', state: 'quota', waived: true }], open_threads: [{ id: 1, bot: 'codex', url: 'u' }] }),
  report: { open: [], entries: [{ id: '2', kind: 'fixed' }, { id: '3', kind: 'rejected' }] } }
  const t = m.tabs(failed)
  const text = counts => counts.map(c => c.tone + c.n).join()
  assert.deepEqual([t.checks, t.findings, t.bots].map(text), ['failed1,waiting1,ready1', 'failed1,ready1,off1', 'failed1,ready1,off1'])
  assert.deepEqual(m.tabs(undefined), { checks: [], findings: [], bots: [] })
  assert.equal(m.tabOf(null, failed), 'checks')
  assert.equal(m.tabOf(null, { ready: ready({ open_threads: [{ id: 1, url: 'u' }] }) }), 'findings')
  assert.equal(m.tabOf(null, { ready: ready() }), 'bots')
  assert.equal(m.tabOf(null, { ready: ready({ closed: true }) }), 'findings')
  assert.equal(m.tabOf(null, undefined), 'bots')
  assert.equal(m.tabOf('bots', failed), 'bots')
  assert.equal(m.tabOf('nonsense', failed), 'checks')
})

test('the sample data covers every state and gives cards and details', () => {
  const { rows, entries } = require('../lib/sample')
  const got = m.ordered(rows, entries)
  assert.equal(got.length, rows.length)
  assert.deepEqual([...new Set(got.map(r => r.state))], ['failed', 'unknown', 'waiting', 'loading', 'ready', 'closed', 'merged'])
  const cards = m.cards(got, entries, { short: () => true, where: () => null })
  const words = cards.flatMap(c => c.bots.map(b => b.tip)).join()
  for (const word of ['reviewing', 'waiting', 'over quota', 'declined', 'waived', 'no findings', 'open findings']) assert.ok(words.includes(word), word)
  for (const c of cards) assert.ok(m.details(entries.get(c.pr)).checks)
})

test('the reader runs four at once, one per pull request, and stops at a rate limit', async () => {
  let now = 0, most = 0, calls = 0, stderr = ''
  const exec = async () => {
    calls++; most = Math.max(most, ++now)
    await new Promise(r => setTimeout(r, 5))
    now--
    return stderr ? { code: 2, stdout: '', stderr } : { code: 1, stdout: JSON.stringify(ready()), stderr: '' }
  }
  const reader = new Reader({ rlp: () => 'rlp', changed: () => {}, exec })
  for (const n of [1, 2, 3, 4, 5, 6, 6, 6]) reader.want(`a/b#${n}`, '/')
  await new Promise(r => setTimeout(r, 60))
  assert.deepEqual([most, calls], [4, 6])
  stderr = `rlp: the limit resets at ${new Date(Date.now() + 1e6).toISOString()}`
  reader.want('a/b#1', '/')
  await new Promise(r => setTimeout(r, 20))
  reader.want('a/b#2', '/')
  await new Promise(r => setTimeout(r, 20))
  assert.equal(calls, 7)
  assert.ok(reader.entries.get('a/b#1').ready)
})

test('at a rate limit, waiting reads wait for the reset', async () => {
  let calls = 0
  let limited = true
  const exec = async () => {
    calls++
    await new Promise(r => setTimeout(r, 2))
    return limited ? { code: 2, stdout: '', stderr: `rlp: the limit resets at ${new Date(Date.now() + 1e6).toISOString()}` } : { code: 1, stdout: JSON.stringify(ready()), stderr: '' }
  }
  const reader = new Reader({ rlp: () => 'rlp', changed: () => {}, exec })
  for (let n = 1; n <= 12; n++) reader.want(`a/b#${n}`, '/')
  await new Promise(r => setTimeout(r, 40))
  assert.equal(calls, 4)
  assert.match(reader.paused(), /reading again at/)
  limited = false
  reader.limited = Date.now() - 1
  reader.pump()
  await new Promise(r => setTimeout(r, 40))
  assert.equal(calls, 12)
  assert.equal(reader.paused(), null)
})

test('reads what is old again, unless nothing of it changes any more', () => {
  const wanted = []
  const done = { report: { entries: [], open: [] }, list: { bots: [] }, fresh: 0 }
  const entries = new Map([
    ['open', { ready: ready(), ...done }],
    ['closed', { ready: ready({ closed: true }), ...done }],
    ['running', { ready: ready({ closed: true, merged: true, checks: [{ name: 'c', state: 'pending' }] }), ...done }],
    ['merged', { ready: ready({ closed: true, merged: true }), ...done }],
    ['fresh', { ready: ready(), ...done, fresh: NOW - 1000 }],
  ])
  readOld({ entries, want: pr => wanted.push(pr) }, [...entries.keys(), 'unread'].map(pr => ({ pr, cwd: '/' })), NOW)
  assert.deepEqual(wanted, ['open', 'closed', 'running'])
})

test('the reader reads only the missing details, and its own reads are no change', async () => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'rlp-'))
  const stamp = path.join(dir, 'stamp')
  const ran = []
  const exec = async (_, args) => {
    ran.push(args[1])
    fs.writeFileSync(stamp, String(ran.length))
    const value = { ready: ready({ closed: true, merged: true, stamp }), report: { open: [], entries: [] }, bots: { bots: [] } }[args[1]]
    return { code: 0, stdout: JSON.stringify(value), stderr: '' }
  }
  const pr = 'a/b#1'
  let done
  const idle = () => done?.()
  const next = () => new Promise(r => { done = r })
  const cache = new Cache(path.join(dir, 'cache'))
  const reader = new Reader({ rlp: () => 'rlp', changed: () => {}, idle, cache, exec })
  reader.want(pr, '/'); await next()
  reader.want(pr, '/', { detail: true }); await next()
  assert.deepEqual(ran, ['ready', 'report', 'bots'])
  assert.deepEqual(await reader.stamped([pr]), [])
  fs.utimesSync(stamp, 1, 1)
  assert.deepEqual(await reader.stamped([pr]), [pr])

  // Another window, or this one after a reload.
  const again = new Reader({ rlp: () => 'rlp', changed: () => {}, cache: new Cache(path.join(dir, 'cache')), exec })
  again.recall(pr)
  assert.ok(!again.entries.get(pr).old && m.isFinal(again.entries.get(pr)))
  assert.equal(fs.statSync(cache.file(pr)).mode & 0o777, 0o600)
  fs.writeFileSync(cache.file(pr), '{')
  assert.equal(cache.get(pr), undefined)
  cache.sweep(Date.now() + 31 * 24 * 3_600_000)
  assert.deepEqual(fs.readdirSync(cache.dir), [])
  fs.rmSync(dir, { recursive: true })
})
