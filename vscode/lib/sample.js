'use strict'
// Invented pull requests in the JSON format of rlp, one for every look.

const url = 'https://github.com/example/app'
const names = ['Build', 'Lint', 'Unit tests', 'Integration tests', 'CodeQL', 'Docs', 'Package']
const passed = [...names.map(name => ({ name, state: 'success', url })), { name: 'Publish', state: 'success', skipped: true }]
const checks = (state, ...list) => list.map(name => ({ name, state, url }))
const ready = more => ({ ready: false, closed: false, conflict: false, behind: false, bots: [], open_threads: [], checks: [], passed, ...more })
const bot = (name, state, more) => ({ bot: name, state, ready: state === 'clean', waived: false, ...more })
const thread = (id, who, path, line) => ({ id, ...who, path, line, url: `${url}#${id}` })
const fixed = (id, at, finding, reason) => ({ id, kind: 'fixed', ...at, finding, reason, fixed_sha: `${id}c4e81f0aa`, url: `${url}#${id}` })
const rejected = (id, at, finding, more) => ({ id, kind: 'rejected', ...at, finding, url: `${url}#${id}`, ...more })
const at = (bot, path, line) => ({ bot, path, line })
const rounds = more => ({ clean: 0, findings: 0, quota: 0, error: 0, declined: 0, pending: 0, ...more })
// `findings`: how many it raised, and how many of them are open.
const review = (name, state, ends, findings = [0, 0]) =>
  ({ bot: name, active: 'on', review: { state, rounds: rounds(ends), findings: { total: findings[0], open: findings[1] } } })
const report = (threads, entries = []) => ({ open: threads.filter(t => t.bot).map(t => ({ ...t, id: String(t.id) })), entries })

const codex = { bot: 'codex' }
const claude = { bot: 'claude' }
const two = [
  { ...thread(11, codex, 'src/download/retry.rs', 71), finding: 'The last attempt waits although none follows' },
  { ...thread(12, codex, 'src/download/mod.rs', 204), finding: 'A canceled download leaves its partial file behind' },
]
const many = [1, 2, 3, 4].map(i => ({ finding: `The handler returns before account ${i} is saved`, ...thread(20 + i, i % 2 ? codex : claude, `packages/server/src/features/accounts/handlers/create_account_${i}.ts`, 40 + i) }))
const person = [thread(30, { author: 'ann' }, null, null)]

const list = [
  [108, 'fix: retry a download that loses its connection', 'fix/download', ['Fix download retry:busy'], {
    ready: ready({ behind: true, checks: [...checks('failure', 'Coverage'), ...checks('pending', 'End-to-end tests')], open_threads: two, bots: [bot('claude', 'clean'), bot('codex', 'findings')] }),
    report: report(two, [
      fixed('7a', at('codex', 'src/download/retry.rs', 40), 'Retry sleeps while it holds the lock', 'The lock is released before the pause now.'),
      fixed('3b', at('claude', 'src/cli.rs', 118), 'The exit code is 0 after the last failed attempt'),
      rejected('5c', at('codex', 'src/download/mod.rs', 12), 'The clock may jump backwards between two attempts', { reason: 'The pauses use a monotonic clock.' }),
      rejected('5d', at('codex', 'src/download/mod.rs', 12), 'The clock may jump backwards', { reason: 'Same as before.', same_as: '5c' }),
      rejected('6e', at('codex', 'README.md', 30), 'The option is not documented', { rule: 'docs-later' }),
    ]),
    list: { bots: [review('claude', 'clean', { clean: 2, findings: 1 }, [1, 0]), review('codex', 'findings', { findings: 4 }, [6, 2]), { ...review('coderabbit', 'quota', { quota: 2 }), active: 'off' }] },
  }],
  [107, 'refactor: move the handlers of accounts, invoices and subscriptions into packages of their own so that each can be released without the others', 'refactor/packages', ['Split packages:busy', 'Review of the split', 'Docs for the packages'], {
    ready: ready({ checks: checks('failure', 'Lint (server)', 'Unit tests (server)'), open_threads: many, bots: [bot('claude', 'findings'), bot('codex', 'findings')] }),
    report: report(many),
    list: { bots: [review('claude', 'findings', { findings: 1 }, [2, 2]), review('codex', 'findings', { findings: 1 }, [2, 2])] },
  }],
  [106, 'docs: explain how to choose the region', 'docs/region', [], {
    ready: ready({ conflict: true, open_threads: person, bots: [bot('claude', 'clean'), bot('codex', 'quota')] }),
    report: report(person),
    list: { bots: [review('claude', 'clean', { clean: 1 }), review('codex', 'quota', { clean: 1, quota: 2 })] },
  }],
  [105, 'feat: export the invoices as CSV', 'feat/export', ['CSV export:busy'], {
    ready: ready({ checks: checks('pending', 'Integration tests', 'Package'), bots: [bot('claude', 'reviewing'), bot('codex', 'waiting')] }),
    report: report([], [fixed('9f', at('claude', 'src/export.rs', 9), 'A comma in a name breaks the row', 'Fields are quoted now.')]),
    list: { bots: [review('claude', 'reviewing', { findings: 1, pending: 1 }, [1, 0]), review('codex', 'waiting', { clean: 1, pending: 1 })] },
  }],
  [104, 'chore: update the linters', 'chore/linters', ['Update linters'], {
    ready: ready({ bots: [bot('claude', 'clean', { ready: false, passes: 1, needed: 2 }), bot('codex', 'declined', { waived: true }), bot('copilot', 'declined')] }),
    report: report([]),
    list: { bots: [review('claude', 'clean', { clean: 1 }), review('codex', 'declined', { declined: 1 }), review('copilot', 'declined', { declined: 1 })] },
  }],
  [103, 'feat: remember the last region', 'feat/region', ['Remember region'], {
    ready: ready({ ready: true, bots: [bot('claude', 'clean'), bot('codex', 'clean')] }),
    report: report([], [fixed('1d', at('codex', 'src/region.rs', 55), 'An empty file makes the start fail', 'An empty file counts as none.')]),
    list: { bots: [review('claude', 'clean', { clean: 2 }), review('codex', 'clean', { clean: 1, findings: 1 }, [1, 0])] },
  }],
  [98, 'test: cover the importer', 'test/import', ['Importer tests'], {
    ready: ready({ passed: [], bots: [bot('claude', 'error'), bot('codex', 'findings'), bot('copilot', 'unknown')] }),
    reportError: "rlp: can't read the review threads: GitHub answered 502",
    list: { bots: [review('claude', 'error', { error: 1 }), review('codex', 'findings', { findings: 1 }, [2, 0]), review('copilot', 'unknown', {})] },
  }],
  [97, 'chore: move to the new runner', '', ['CSV export:busy'], {
    ready: ready({ checks: checks('pending', 'Build'), bots: [bot('claude', 'waiting')] }),
  }],
  [102, 'fix: keep the order of the columns', '', ['Column order'], {
    ready: ready({ closed: true, merged: true, bots: [bot('claude', 'clean'), bot('codex', 'clean')] }),
    report: report([], [
      fixed('2e', at('codex', 'src/table.rs', 81), 'Two columns of the same name swap places', 'The position breaks the tie.'),
      rejected('4a', at('claude', 'src/table.rs', 12), 'The map could be a vector', { reason: 'A matter of taste, no effect.' }),
    ]),
    list: { bots: [review('claude', 'clean', { clean: 1, findings: 1 }, [1, 0]), review('codex', 'clean', { clean: 1, findings: 1 }, [1, 0])] },
  }],
  [101, 'feat: try another parser', '', ['Parser experiment'], {
    ready: ready({ closed: true, merged: false, bots: [bot('claude', 'clean')] }),
    report: report([]),
    list: { bots: [review('claude', 'clean', { clean: 1 })] },
  }],
  [100, 'fix: read the settings of the team', 'fix/team', ['Team settings'], { ready: null, error: "rlp: can't reach GitHub: the connection timed out" }],
  [99, 'feat: search in the archive', 'feat/search', ['Archive search:busy'], undefined],
]

// One of another repository, one from before a reload.
const OTHER = { 97: 'example/library' }
list.find(l => l[0] === 103)[4].old = true

const prOf = number => `${OTHER[number] ?? 'example/app'}#${number}`
const rows = list.map(([number, title, branch, sessions]) => ({
  pr: prOf(number),
  title,
  branch: branch || null,
  cwd: null,
  open: true,
  live: true,
  trees: branch ? [{ path: `/example/app/.worktrees/${branch.split('/')[1]}`, branch }] : [],
  sessions: sessions.map((s, i) => ({ id: `sample-${number}-${i}`, name: s.split(':')[0], cwd: null, agent: 'claude', running: true, status: s.endsWith(':busy') ? 'busy' : 'idle' })),
}))

// Bots that are off and never reviewed, and one switched by a label.
for (const [, , , , entry] of list) {
  if (!entry?.list) continue
  entry.list.source = 'user'
  for (const name of ['copilot', 'gemini', 'sourcery']) {
    if (!entry.list.bots.some(b => b.bot === name)) entry.list.bots.push({ bot: name, active: 'off' })
  }
}
list[0][4].list.bots[2].label = true
list[0][4].list.source = 'local'
list[2][4].list.warnings = ['codex is over its quota, so the pull request waits for it until you turn it off']

module.exports = { REPO: 'example/app#', rows, entries: new Map(list.filter(l => l[4]).map(l => [prOf(l[0]), l[4]])) }
