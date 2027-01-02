import { expect, mock, test } from 'claude-code/testing'

import { clip, width } from './clip'
import { columns } from './draw'
import { keepOf } from './ended'
import { failure } from './read'
import { checkRows, findingRows, versions } from './rows'
import { VERSION } from './version'
import { above } from './vscode'
import { brief, line, merge, prTone, row } from './text'
import { flipped } from './view'

declare function setTimeout(run: () => void, ms: number): unknown

const PANE = {
  plugin: 'review-loop',
  component: 'Pane',
  requestId: 'rlp',
  props: {
    title: 'Review bots',
    isFocused: false,
    bodyColumns: 80,
    placement: 'dock',
    scroll: { offset: 0, bodyRows: 20 },
    view: {},
  },
} as const

const BAND = {
  plugin: 'review-loop',
  component: 'AbovePrompt',
  props: {
    hasSurvey: false,
    isCollapsed: false,
    isWorking: false,
    maxRows: 10,
    bodyColumns: 120,
    scroll: { offset: 0, bodyRows: 9 },
    view: {},
  },
} as const

const LIST = {
  source: 'local',
  file: '/repo/.git/review-loop.toml',
  bots: [
    {
      bot: 'codex',
      active: 'on',
      can_request: true,
      review: {
        state: 'reviewing',
        rounds: { clean: 2, findings: 1, quota: 1, error: 0, declined: 0, pending: 1 },
        findings: { total: 3, open: 1 },
      },
    },
    {
      bot: 'graphite',
      active: 'off',
      can_request: false,
      review: {
        state: 'findings',
        rounds: { clean: 0, findings: 3, quota: 0, error: 0, declined: 0, pending: 0 },
        findings: { total: 1, open: 0 },
      },
    },
    { bot: 'sourcery', active: 'off', can_request: true },
  ],
}

const READY = {
  ready: false,
  bots: [{ bot: 'codex', ready: false, waived: false, state: 'reviewing' }],
  open_threads: [{ bot: 'codex' }, { bot: null }],
  checks: [{ name: 'build', state: 'pending' }],
  conflict: false,
  behind: false,
  closed: false,
}

// A pull request without open threads: the pane opens on its bots.
const QUIET = { ...READY, open_threads: [] }

const REPORT = {
  entries: [
    { id: '1', kind: 'rejected', bot: 'codex', path: 'src/a.rs', line: 3, url: 'https://x/1', reason: 'Checked in parse().' },
    { id: '2', kind: 'rejected', bot: 'codex', path: 'src/a.rs', line: 3, url: 'https://x/2', reason: 'Checked in parse().', same_as: '1' },
    { id: '3', kind: 'fixed', bot: 'claude', path: 'src/b.rs', line: null, url: 'https://x/3', fixed_sha: 'abcdef1234' },
    { id: '4', kind: 'rejected', bot: null, path: null, url: 'https://x/4', reason: 'tests', rule: 'unwrap' },
  ],
  open: [] as object[],
}

// A finding nobody answered yet.
const OPEN = { id: '5', bot: 'codex', path: 'src/c.rs', line: 9, url: 'https://x/5' }

type Run = { argv: readonly string[] }

type Answer = { exitCode: number; stdout: string; stderr: string }

const DONE: Answer = { exitCode: 0, stdout: '', stderr: '' }

// Stands for the engine under the plugin: rlp answers with `list`, unless
// `answer` answers for it, gh with the pull request of the checkout, the
// first of `checkout` each time, or with MERGED for a pull request in
// `closed`, which is merged unless it is in `dropped`. Every program run is kept in `runs`, every pane opened in
// `opened`. A run that `hold` gives a promise for waits for it first. A file
// has the time `stats` gives it, or is missing. The clock moves only when
// the test moves the one returned.
function engine(
  on: any,
  runs: string[][],
  gh = 0,
  {
    list = LIST as object,
    checkout = ['7'],
    answer = (_: readonly string[]): Answer | { deny: string } | null => null,
    ran = Promise.resolve(),
    closed = new Set<string>(),
    dropped = new Set<string>(),
    opened = [] as string[],
    ready = QUIET as object,
    report = REPORT as object,
    version = 'rlp 0.1.7\n',
    hold = (_: readonly string[]): Promise<void> | null => null,
    surfaces = ['terminal'] as string[],
    stats = new Map<string, number>(),
    store = new Map<string, unknown>(),
    session = 's1',
    info = { platform: 'macos' } as object,
    env = {} as Record<string, string>,
    toasts = [] as string[],
    files = new Map<string, string>(),
    taken = true,
  } = {},
) {
  on('session.surfaces', () => ({ value: [...surfaces] }))
  on('session.info', () => ({ value: { transcriptPath: '', ...info } }))
  on('env.get', (_: unknown, e: { name: string }) => ({ value: env[e.name] }))
  on('session.id', () => ({ value: session }))
  on('store.get', (_: unknown, e: { key: string }) => ({ value: store.get(e.key) }))
  on('store.set', (_: unknown, e: { key: string; value: unknown }) => {
    store.set(e.key, e.value)

    return { value: undefined }
  })
  on('command.register', () => ({ value: { command: 'rlp' } }))
  on('ui.open', (_: unknown, e: { id: string }) => {
    opened.push(e.id)

    return { value: { isPlaced: true } }
  })
  on('ui.close', (_: unknown, e: { id: string }) => {
    opened.splice(opened.indexOf(e.id), 1)

    return { value: undefined }
  })
  on('ui.toast', (_: unknown, e: { text: string }) => {
    toasts.push(e.text)

    return { value: undefined }
  })
  on('ui.panes', () => ({
    value: opened.map(id => ({ id, title: id, isShown: true, isFocused: false, isPlaced: true })),
  }))
  on('fs.stat', (_: unknown, e: { path: string }) => {
    const time = stats.get(e.path)
    if (time === undefined) return { deny: `no such file: ${e.path}` }

    return { value: { kind: 'file', size: 0, mtimeMs: time, isLink: false } }
  })
  on('fs.exists', (_: unknown, e: { path: string }) => ({ value: files.has(e.path) }))
  // The extension takes a request at once, unless it crashed.
  on('fs.write', (_: unknown, e: { path: string; text: string }) => {
    files.set(taken ? `taken:${e.path}` : e.path, e.text)

    return { value: undefined }
  })
  on('fs.remove', (_: unknown, e: { path: string }) => {
    files.delete(e.path)

    return { value: undefined }
  })
  on('session.start', (_: unknown, e: { cwd: string }) => ({ cwd: e.cwd }))
  on('tool.call', async () => {
    await ran

    return { result: {} }
  })
  on('process.run', async (_: unknown, e: Run) => {
    runs.push([...e.argv])
    await hold(e.argv)
    const answered = answer(e.argv)
    if (answered !== null) return 'deny' in answered ? answered : { value: answered }
    if (e.argv[0] === 'git' && e.argv[1] === 'remote') {
      const remotes = [
        'origin\tgit@github.com:me/repo.git (fetch)',
        'upstream\thttps://github.com/Owner/repo.git (fetch)',
      ]

      return { value: { exitCode: 0, stdout: `${remotes.join('\n')}\n`, stderr: '' } }
    }
    if (e.argv[0] === 'gh') {
      const number = checkout.length > 1 ? checkout.shift() : checkout[0]

      return {
        value: {
          exitCode: gh,
          stdout: `https://github.com/owner/repo/pull/${number}\n`,
          stderr: '',
        },
      }
    }
    if (e.argv[1] === '--version') return { value: { exitCode: 0, stdout: version, stderr: '' } }
    if (e.argv[2] === 'report') return { value: { exitCode: 0, stdout: JSON.stringify(report), stderr: '' } }
    if (e.argv[2] === 'ready') {
      const pr = e.argv[3] ?? ''
      const told = { ...(ready as { ready: boolean }), closed: closed.has(pr), merged: closed.has(pr) && !dropped.has(pr) }

      return { value: { exitCode: told.ready ? 0 : 1, stdout: JSON.stringify(told), stderr: '' } }
    }

    return { value: { exitCode: 0, stdout: JSON.stringify(list), stderr: '' } }
  })

  return mock.clock(on)
}

// Lets the refreshes the plugin started without waiting for them finish.
async function settle() {
  await new Promise<void>(resolve => setTimeout(resolve, 20))
}

// Opens the pane, as /rlp does: only then are the bots read.
async function open($: any) {
  await $.command.run({ command: 'rlp', args: '' } as never)
  await settle()
}

// The labels of the pane's buttons for pull requests are filled up with spaces.
const trimmed = (label: unknown) => (typeof label === 'string' ? label.replace(/\u00a0+$/, '') : undefined)

// The pull request the pane shows: the one whose button is primary.
async function shownIn(ui: any): Promise<string | undefined> {
  const buttons: any[] = await ui.findAll({ type: 'Button' })

  return buttons.find(one => one.key?.startsWith('pr:') && one.props.variant === 'primary')?.key.slice('pr:'.length)
}

for (const surface of ['terminal', 'desktop'] as const) {
  test(`the pane lists the bots of the pull request (${surface})`, async ($, on) => {
    const runs: string[][] = []
    engine(on, runs)
    await $.session.start({ cwd: '/', surface, isInteractive: true })
    await open($)
    await $.tool.call({ tool: 'Bash', command: 'rlp watch owner/repo#42 --request' })

    const ui = await $.ui.mount({ ...PANE, surface })
    expect(await shownIn(ui)).toBe('owner/repo#42')
    // A choice for the checkout alone says so, by the button that undoes it.
    expect((await ui.find({ type: 'Text', text: /checkout/ }))?.text).toBe('(this checkout only)')
    expect((await ui.find({ type: 'Button', key: 'reset' }))?.props).toMatchObject({ label: '↺ reset' })
    expect(runs).toContainEqual(['rlp', '--json', 'bots', 'owner/repo#42', '--max-age', '120'])
    // A bot in columns: its name, the sign and word of its state, its
    // reviews and the button that switches it.
    expect((await ui.find({ type: 'Button', key: 'codex' }))?.props).toMatchObject({ label: 'turn off' })
    expect(await ui.find({ type: 'Text', text: '👀' })).toBeDefined()
    expect(await ui.find({ type: 'Text', text: 'reviewing' })).toBeDefined()
    expect(await ui.find({ type: 'Text', text: '4 reviews · 1 pending · 3 findings, 1 open' })).toBeDefined()
    // Off: a bot that reviewed shows its state, in the columns of its part;
    // the others share a line.
    expect(await ui.find({ type: 'Text', text: 'ACTIVE' })).toBeDefined()
    // The bots that are off show once unfolded.
    expect((await ui.find({ type: 'Button', key: 'fold' }))?.props).toMatchObject({ label: '▸ off (2)' })
    expect(await ui.find({ type: 'Button', key: 'sourcery' })).toBeUndefined()
    await ui.press({ key: 'fold' })
    expect((await ui.find({ type: 'Button', key: 'fold' }))?.props).toMatchObject({ label: '▾ off (2)' })
    expect((await ui.find({ type: 'Button', key: 'graphite' }))?.props).toMatchObject({ label: 'turn on' })
    expect((await ui.find({ type: 'Text', text: 'graphite' }))?.props).toMatchObject({ color: 'subtle' })
    expect(await ui.find({ type: 'Text', text: 'resolved' })).toBeDefined()
    expect((await ui.find({ type: 'Button', key: 'sourcery' }))?.props).toMatchObject({ label: '+ sourcery' })
    await ui.unmount()
  })
}

test('a press switches the bot', async ($, on) => {
  const runs: string[][] = []
  engine(on, runs)
  await $.session.start({ cwd: '/', surface: 'desktop', isInteractive: true })
  await open($)

  const ui = await $.ui.mount({ ...PANE, surface: 'desktop' })
  await ui.press({ key: 'codex' })
  await ui.press({ key: 'fold' })
  await ui.press({ key: 'sourcery' })
  await ui.press({ key: 'reset' })
  // For the pull request alone, with its labels.
  expect(runs).toContainEqual(['rlp', 'bots', 'off', 'codex', '--pr', 'owner/repo#7'])
  expect(runs).toContainEqual(['rlp', 'bots', 'on', 'sourcery', '--pr', 'owner/repo#7'])
  expect(runs).toContainEqual(['rlp', 'bots', 'reset', '--local'])
  await ui.unmount()
})

test('a press turns off a bot that is on by itself', async ($, on) => {
  const runs: string[][] = []
  engine(on, runs, 0, { list: { ...LIST, bots: LIST.bots.map(bot => (bot.bot === 'codex' ? { ...bot, active: 'auto' } : bot)) } })
  await $.session.start({ cwd: '/', surface: 'desktop', isInteractive: true })
  await open($)
  const ui = await $.ui.mount({ ...PANE, surface: 'desktop' })
  expect((await ui.find({ type: 'Button', key: 'codex' }))?.props).toMatchObject({ label: 'turn off' })
  await ui.press({ key: 'codex' })
  expect(runs).toContainEqual(['rlp', 'bots', 'off', 'codex', '--pr', 'owner/repo#7'])
  await ui.unmount()
})

test('without a call of rlp, the pull request of the checkout counts', async ($, on) => {
  const runs: string[][] = []
  engine(on, runs)
  await $.session.start({ cwd: '/', surface: 'desktop', isInteractive: true })
  await open($)

  const ui = await $.ui.mount({ ...PANE, surface: 'desktop' })
  expect(await shownIn(ui)).toBe('owner/repo#7')
  await ui.unmount()
})

test('without a pull request, the pane still lists the bots', async ($, on) => {
  const runs: string[][] = []
  engine(on, runs, 1)
  await $.session.start({ cwd: '/', surface: 'desktop', isInteractive: true })
  await open($)

  const ui = await $.ui.mount({ ...PANE, surface: 'desktop' })
  expect((await ui.find({ type: 'Text', text: /pull request in this session/ }))?.text).toBe(
    'No active pull request in this session',
  )
  expect(runs).toContainEqual(['rlp', '--json', 'bots'])
  expect(await ui.find({ type: 'Button', key: 'legend' })).toBeUndefined()
  await ui.unmount()
})

test('a button unfolds what the signs in the pane mean', async ($, on) => {
  engine(on, [], 0)
  await $.session.start({ cwd: '/', surface: 'desktop', isInteractive: true })
  await open($)

  const ui = await $.ui.mount({ ...PANE, surface: 'desktop' })
  const meaning = () => ui.find({ type: 'Text', text: 'behind its base' })
  expect(await meaning()).toBeUndefined()
  await ui.press({ key: 'legend' })
  expect(await meaning()).toBeDefined()
  expect((await ui.find({ type: 'Button', key: 'legend' }))?.text).toBe('▾ legend')
  await ui.press({ key: 'legend' })
  expect(await meaning()).toBeUndefined()
  await ui.unmount()
})

test('without a pull request, a bot is switched for the checkout', async ($, on) => {
  const runs: string[][] = []
  engine(on, runs, 1, { list: { ...LIST, source: 'user', file: undefined } })
  await $.session.start({ cwd: '/', surface: 'desktop', isInteractive: true })
  await open($)

  const ui = await $.ui.mount({ ...PANE, surface: 'desktop' })
  await ui.press({ key: 'codex' })
  expect(runs).toContainEqual(['rlp', 'bots', 'off', '--local', 'codex'])
  await settle()
  await ui.unmount()
})

test('an error of rlp is shown', async ($, on) => {
  on('command.register', () => ({ value: { command: 'rlp' } }))
  on('ui.open', () => ({ value: { isPlaced: true } }))
  mock.clock(on)
  on('session.surfaces', () => ({ value: ['terminal'] }))
  on('session.id', () => ({ value: 's1' }))
  on('session.info', () => ({ value: { transcriptPath: '', platform: 'macos' } }))
  on('env.get', () => ({ value: undefined }))
  on('store.get', () => ({ value: undefined }))
  on('store.set', () => ({ value: undefined }))
  on('session.start', (_, e) => ({ cwd: e.cwd }))
  on('ui.panes', () => ({
    value: [{ id: 'rlp', title: '', isShown: true, isFocused: false, isPlaced: true }],
  }))
  on('process.run', () => ({
    value: {
      exitCode: 2,
      stdout: '',
      stderr: 'rlp: no GitHub token\n',
      isStdoutTruncated: false,
      isStderrTruncated: false,
    },
  }))
  await $.session.start({ cwd: '/', surface: 'desktop', isInteractive: true })
  await open($)

  const ui = await $.ui.mount({ ...PANE, surface: 'desktop' })
  expect((await ui.find({ type: 'Text', text: /token/ }))?.text).toBe('rlp: no GitHub token')
  await ui.unmount()
})

test('a bot is switched with the labels of the pull request the pane shows', async ($, on) => {
  const runs: string[][] = []
  engine(on, runs, 0, { list: { ...LIST, source: 'user', file: undefined } })
  await $.session.start({ cwd: '/', surface: 'desktop', isInteractive: true })
  await open($)

  const ui = await $.ui.mount({ ...PANE, surface: 'desktop' })
  await ui.press({ key: 'codex' })
  expect(runs).toContainEqual(['rlp', 'bots', 'off', 'codex', '--pr', 'owner/repo#7'])
  expect(await ui.find({ type: 'Button', key: 'reset' })).toBeUndefined()
  await settle()

  // A pull request of another repository the same way.
  await $.tool.call({ tool: 'Bash', command: 'rlp status x/y#9' })
  await settle()
  await ui.press({ key: 'codex' })
  expect(runs).toContainEqual(['rlp', 'bots', 'off', 'codex', '--pr', 'x/y#9'])
  await settle()
  await ui.unmount()
})

test('a bot on by itself is turned off by naming the others', async ($, on) => {
  const runs: string[][] = []
  const auto = (name: string) => (bot: (typeof LIST.bots)[number]) => (bot.bot === name ? { ...bot, active: 'auto' } : bot)
  engine(on, runs, 1, { list: { ...LIST, source: 'user', file: undefined, bots: LIST.bots.map(auto('codex')).map(auto('graphite')) } })
  await $.session.start({ cwd: '/', surface: 'desktop', isInteractive: true })
  await open($)

  const ui = await $.ui.mount({ ...PANE, surface: 'desktop' })
  // Without a list, rlp starts from the required bots.
  await ui.press({ key: 'codex' })
  expect(runs).toContainEqual(['rlp', 'bots', 'on', '--local', 'graphite'])
  await settle()
  await ui.unmount()
})

test('the only bot on by itself is turned off by name', async ($, on) => {
  const runs: string[][] = []
  const list = { ...LIST, source: 'user', file: undefined, bots: LIST.bots.map(bot => (bot.bot === 'codex' ? { ...bot, active: 'auto' } : bot)) }
  engine(on, runs, 1, { list })
  await $.session.start({ cwd: '/', surface: 'desktop', isInteractive: true })
  await open($)

  const ui = await $.ui.mount({ ...PANE, surface: 'desktop' })
  await ui.press({ key: 'codex' })
  expect(runs).toContainEqual(['rlp', 'bots', 'off', '--local', 'codex'])
  await settle()
  await ui.unmount()
})

test('a bot is not switched while the repository of the checkout is unknown', async ($, on) => {
  const runs: string[][] = []
  engine(on, runs, 1, {
    list: { ...LIST, source: 'user', file: undefined },
    answer: argv => (argv[1] === 'remote' ? { exitCode: 128, stdout: '', stderr: 'not a git repository\n' } : null),
  })
  await $.session.start({ cwd: '/', surface: 'desktop', isInteractive: true })
  await open($)

  const ui = await $.ui.mount({ ...PANE, surface: 'desktop' })
  await ui.press({ key: 'codex' })
  expect(runs.some(argv => argv[1] === 'bots' && argv[2] === 'off')).toBe(false)
  expect(await ui.find({ type: 'Text', text: /git remote failed/ })).toBeDefined()
  await ui.unmount()
})

test('a watch in the Monitor tool names its pull request', async ($, on) => {
  const runs: string[][] = []
  engine(on, runs)
  await $.session.start({ cwd: '/', surface: 'terminal', isInteractive: true })
  await $.tool.call({ tool: 'Monitor', command: 'rlp watch owner/repo#5 2>&1' } as never)
  await settle()
  expect(runs).toContainEqual(['rlp', '--json', 'ready', 'owner/repo#5', '--max-age', '120'])
})

test('a session nobody looks at asks nothing', async ($, on) => {
  const runs: string[][] = []
  engine(on, runs, 0, { surfaces: [] })
  await $.session.start({ cwd: '/', surface: null, isInteractive: false })
  await $.tool.call({ tool: 'Bash', command: 'rlp ready owner/repo#5' })
  await settle()
  expect(runs).toEqual([])
})

test('a surface that attaches later, as VS Code does, shows the pull request', async ($, on) => {
  const runs: string[][] = []
  const surfaces: string[] = []
  engine(on, runs, 0, { surfaces })
  on('session.attach', (_: unknown, e: { clientId: string }) => ({ clientId: e.clientId }))
  await $.session.start({ cwd: '/', surface: null, isInteractive: false })
  await $.tool.call({ tool: 'Bash', command: 'rlp ready owner/repo#5' })
  await settle()
  expect(runs).toEqual([])
  surfaces.push('vscode')
  await $.session.attach({ surface: 'vscode', clientId: 'vscode:default' })
  await settle()
  expect(runs).toContainEqual(['rlp', '--json', 'ready', 'owner/repo#5', '--max-age', '120'])
  const band = await $.ui.mount({ ...BAND, surface: 'vscode' })
  expect(await band.find({ type: 'Link', text: '#5' })).toBeDefined()
})

test('an error shows the line that says what went wrong', async () => {
  const clap = "error: unexpected argument '--max-age' found\n\nUsage: rlp ready <PR>\n\nFor more information, try '--help'.\n"
  expect(failure(clap, 'x')).toBe("error: unexpected argument '--max-age' found")
  expect(failure('rlp: no access\n', 'x')).toBe('rlp: no access')
  expect(failure('something\nelse\n', 'x')).toBe('else')
  expect(failure('', 'x')).toBe('x')
})

test('a call of rlp adds the pull request it names', async ($, on) => {
  const runs: string[][] = []
  engine(on, runs)
  await $.session.start({ cwd: '/', surface: 'desktop', isInteractive: true })
  await open($)
  const ui = await $.ui.mount({ ...PANE, surface: 'desktop' })
  // With several pull requests, the pane has a button for each.
  const names = async (pr: string) => expect(await ui.find({ type: 'Button', key: `pr:${pr}` })).toBeDefined()

  await $.tool.call({
    tool: 'Bash',
    command: 'rlp reject owner/repo#42 1 --reason "fixed in https://github.com/owner/repo/pull/9"',
  })
  expect(await shownIn(ui)).toBe('owner/repo#42')
  await $.tool.call({
    tool: 'Bash',
    command: 'rlp status a/b#1 && ~/.cargo/bin/rlp ready https://github.com/c/d/pull/2; echo a/b#3',
  })
  await names('c/d#2')
  // A command without rlp, or a call that names none, adds none.
  await $.tool.call({ tool: 'Bash', command: 'echo owner/repo#5' })
  await $.tool.call({ tool: 'Bash', command: "rlp bots --reason 'see x/y#6'" })
  for (const pr of ['a/b#1', 'a/b#3', 'owner/repo#5', 'x/y#6']) {
    expect(await ui.find({ type: 'Button', key: `pr:${pr}` })).toBeUndefined()
  }
  await $.tool.call({ tool: 'mcp__rlp__rlp_ready', pr: 'github:e/f#3' } as never)
  await names('e/f#3')
  await $.tool.call({ tool: 'Bash', command: `rlp status "g/h#4" --reason 'i/j#5'` })
  await names('g/h#4')
  // An rlp call quoted in a reason is no call of its own.
  await $.tool.call({
    tool: 'Bash',
    command: 'rlp reject k/l#7 1 --reason "use rlp status m/n#8; then retry"',
  })
  await names('k/l#7')
  await ui.unmount()
})

test('the open pane stays on its pull request while others join', { options: { keepMerged: '0' } }, async ($, on) => {
  const closed = new Set<string>()
  const runs: string[][] = []
  engine(on, runs, 0, { closed })
  await $.session.start({ cwd: '/', surface: 'desktop', isInteractive: true })
  const call = async (pr: string) => {
    await $.tool.call({ tool: 'Bash', command: `rlp watch ${pr}` })
    await settle()
  }
  await call('owner/repo#5')
  await call('owner/repo#6')
  // Nothing was chosen yet: the pane opens on the one named last.
  await open($)
  const ui = await $.ui.mount({ ...PANE, surface: 'desktop' })
  const shows = async (n: number) => expect(await shownIn(ui)).toBe(`owner/repo#${n}`)
  await shows(6)
  // It stays there, whether the user chose it or not.
  await call('owner/repo#7')
  await shows(6)
  await ui.press({ key: 'pr:owner/repo#5' })
  await call('owner/repo#8')
  await call('owner/repo#6')
  await shows(5)
  // Only once it is merged or closed, another takes its place, and stays.
  closed.add('owner/repo#5')
  const report = ['rlp', '--json', 'report', 'owner/repo#8']
  const reported = () => runs.some(argv => report.every((arg, i) => argv[i] === arg))
  expect(reported()).toBe(false)
  await call('owner/repo#5')
  await shows(8)
  // Its findings, which the band did not need, are read at once.
  expect(reported()).toBe(true)
  await call('owner/repo#9')
  await shows(8)
  await ui.unmount()
})

test('without a call of rlp, the pull request follows the checkout', async ($, on) => {
  const runs: string[][] = []
  engine(on, runs, 0, { checkout: ['7', '8'] })
  await $.session.start({ cwd: '/', surface: 'desktop', isInteractive: true })
  await $.command.run({ command: 'rlp', args: '' } as never)

  const ui = await $.ui.mount({ ...PANE, surface: 'desktop' })
  expect(await shownIn(ui)).toBe('owner/repo#8')
  await ui.unmount()
})

test('a failed switch stays shown until one succeeds', async ($, on) => {
  const runs: string[][] = []
  let fail = true
  engine(on, runs, 0, {
    answer: argv =>
      argv[1] === 'bots' && argv[2] !== undefined && argv[2] !== 'on' && fail
        ? { exitCode: 2, stdout: '', stderr: `rlp: can't ${argv[2]}\n` }
        : null,
  })
  await $.session.start({ cwd: '/', surface: 'desktop', isInteractive: true })
  await open($)
  const ui = await $.ui.mount({ ...PANE, surface: 'desktop' })

  await ui.press({ key: 'codex' })
  expect((await ui.find({ type: 'Text', text: /can't/ }))?.text).toBe("rlp: can't off")
  await ui.press({ key: 'reset' })
  expect((await ui.find({ type: 'Text', text: /can't/ }))?.text).toBe("rlp: can't reset")
  fail = false
  await ui.press({ key: 'fold' })
  await ui.press({ key: 'sourcery' })
  expect(await ui.find({ type: 'Text', text: /can't/ })).toBeUndefined()
  await ui.unmount()
})

test('the bots of a pull request rlp can not read are not shown', async ($, on) => {
  const runs: string[][] = []
  engine(on, runs, 0, {
    answer: argv =>
      argv.includes('x/y#9') ? { exitCode: 2, stdout: '', stderr: 'rlp: no access\n' } : null,
  })
  await $.session.start({ cwd: '/', surface: 'desktop', isInteractive: true })
  await open($)
  const ui = await $.ui.mount({ ...PANE, surface: 'desktop' })
  expect(await ui.find({ type: 'Button', key: 'codex' })).toBeDefined()

  await $.tool.call({ tool: 'Bash', command: 'rlp status x/y#9' })
  expect((await ui.find({ type: 'Text', text: /no access/ }))?.text).toBe('rlp: no access')
  expect(await ui.find({ type: 'Button', key: 'codex' })).toBeUndefined()
  await ui.unmount()
})

test('a running rlp call already shows its pull request', async ($, on) => {
  const runs: string[][] = []
  let done = () => {}
  const ran = new Promise<void>(resolve => {
    done = resolve
  })
  engine(on, runs, 0, { ran })
  await $.session.start({ cwd: '/', surface: 'terminal', isInteractive: true })
  await open($)
  const call = $.tool.call({ tool: 'Bash', command: 'rlp watch owner/repo#9' })
  await new Promise<void>(resolve => setTimeout(resolve, 20))
  expect(runs).toContainEqual(['rlp', '--json', 'bots', 'owner/repo#9', '--max-age', '120'])
  const ui = await $.ui.mount({ ...PANE, surface: 'terminal' })
  expect(await shownIn(ui)).toBe('owner/repo#9')
  done()
  await call
  await ui.unmount()
})

test('a switch whose rlp does not start shows why', async ($, on) => {
  const runs: string[][] = []
  engine(on, runs, 0, {
    answer: argv => (argv[2] === 'off' ? { deny: 'rlp timed out' } : null),
  })
  await $.session.start({ cwd: '/', surface: 'desktop', isInteractive: true })
  await open($)
  const ui = await $.ui.mount({ ...PANE, surface: 'desktop' })
  await ui.press({ key: 'codex' })
  expect((await ui.find({ type: 'Text', text: /timed out/ }))?.text).toContain('rlp timed out')
  await ui.unmount()
})

test('the band shows a line for each pull request and opens the pane on it', async ($, on) => {
  const runs: string[][] = []
  const opened: string[] = []
  engine(on, runs, 0, { opened, ready: READY })
  await $.session.start({ cwd: '/', surface: 'terminal', isInteractive: true })
  // The pane opens only when asked for.
  expect(opened).toEqual([])
  await $.tool.call({ tool: 'Bash', command: 'rlp watch owner/repo#42' })
  await $.tool.call({ tool: 'Bash', command: 'rlp watch other/repo#5' })

  const band = await $.ui.mount({ ...BAND, surface: 'terminal' })
  // A pull request of a remote of the checkout is named by its number alone.
  expect((await band.find({ type: 'Button', key: 'browse:owner/repo#42' }))?.text).toBe('#42')
  expect((await band.find({ type: 'Button', key: 'browse:other/repo#5' }))?.text).toBe('other/repo#5')
  expect((await band.find({ type: 'Text', text: /codex/ }))?.text).toBe('codex 👀 1')
  expect((await band.find({ type: 'Text', text: /check/ }))?.text).toBe('checks 🟡 1')
  expect((await band.find({ type: 'Text', text: /💬/ }))?.text).toBe('💬 1')
  expect((await band.find({ type: 'Button', key: 'open:owner/repo#42' }))?.props).toMatchObject({ label: '➜]' })
  await band.press({ key: 'open:owner/repo#42' })
  expect(opened).toEqual(['rlp'])
  const pane = await $.ui.mount({ ...PANE, surface: 'terminal' })
  // The buttons name the pull requests as the band does; the one shown is
  // primary, and each has a sign that opens its page.
  const button = async (pr: string) => {
    const props = (await pane.find({ type: 'Button', key: `pr:${pr}` }))?.props

    return { ...props, label: trimmed(props?.label) }
  }
  expect(await button('owner/repo#42')).toMatchObject({ label: '#42', dimColor: false, variant: 'primary' })
  expect(await button('other/repo#5')).toMatchObject({ label: 'other/repo#5', dimColor: true, variant: 'secondary' })
  expect((await pane.findAll({ type: 'Button', text: /↗/ })).map(sign => sign.props.key).sort()).toEqual([
    'browse:other/repo#5',
    'browse:owner/repo#42',
  ])
  // Below the list, badges spell out what the band says by its signs.
  expect(await pane.find({ type: 'Text', text: '💬 1 open thread' })).toBeDefined()
  await pane.press({ key: 'pr:other/repo#5' })
  expect(await button('other/repo#5')).toMatchObject({ dimColor: false })
  await pane.unmount()
  // The button of another pull request switches the open pane to it; the
  // button of the one it shows closes it, and the next opens it again.
  await band.press({ key: 'open:owner/repo#42' })
  expect(opened).toEqual(['rlp', 'rlp'])
  opened.length = 1
  await band.press({ key: 'open:owner/repo#42' })
  expect(opened).toEqual([])
  await band.press({ key: 'open:owner/repo#42' })
  expect(opened).toEqual(['rlp'])
  await band.unmount()
})

test('the pane lists the pull requests with their titles', async ($, on) => {
  const title = 'fix: wait for required checks that have not started yet'
  engine(on, [], 0, {
    answer: argv =>
      argv[2] === 'ready' && argv[3] === 'owner/repo#42'
        ? { exitCode: 1, stdout: JSON.stringify({ ...READY, title }), stderr: '' }
        : null,
  })
  await $.session.start({ cwd: '/', surface: 'terminal', isInteractive: true })
  await $.tool.call({ tool: 'Bash', command: 'rlp watch owner/repo#8' })
  await $.tool.call({ tool: 'Bash', command: 'rlp watch owner/repo#42' })
  await settle()
  const mount = async (bodyColumns: number) =>
    $.ui.mount({ ...PANE, props: { ...PANE.props, bodyColumns }, surface: 'terminal' })
  const pane = await mount(80)
  const label = async (ui: typeof pane, n: number) => {
    const props = (await ui.find({ type: 'Button', key: `pr:owner/repo#${n}` }))?.props

    return { ...props, label: trimmed(props?.label) }
  }
  expect(await label(pane, 42)).toMatchObject({ label: `#42 ${title}`, variant: 'primary' })
  // An older rlp tells no title.
  expect(await label(pane, 8)).toMatchObject({ label: '#8', variant: 'secondary' })
  // The title stands in the list alone.
  expect(await pane.findAll({ text: title, type: 'Text' })).toEqual([])
  expect(await pane.findAll({ text: title, type: 'Link' })).toEqual([])
  await pane.unmount()
  const narrow = await mount(30)
  expect(await label(narrow, 42)).toMatchObject({ label: '#42 fix: wait for req…' })
  await narrow.unmount()
  const tiny = await mount(8)
  expect(await label(tiny, 42)).toMatchObject({ label: '#42' })
  await tiny.unmount()
  // The band shows the title after the number, dim, and gives it way first.
  const band = await $.ui.mount({ ...BAND, surface: 'terminal' })
  expect((await band.find({ key: 'name:owner/repo#42' }))?.text).toBe(`#42${title}`)
  expect((await band.findAll({ type: 'Text', text: title })).some(one => one.props.dimColor === true)).toBe(true)
  expect((await band.find({ type: 'Text', text: title }))?.props).toMatchObject({ wrap: 'truncate-end' })
  // An older rlp tells no title.
  expect((await band.find({ key: 'name:owner/repo#8' }))?.text).toMatch(/#8$/)
  // Where the band is narrow, the cut stops short of the longest number.
  expect((await band.find({ key: 'names' }))?.props).toMatchObject({ minWidth: '#42 …'.length })
  await band.unmount()
})

test('a text is cut to the columns there are', () => {
  expect(clip('a title', 7)).toBe('a title')
  expect(clip('a title', 6)).toBe('a tit…')
  expect(clip('a title', 3)).toBe('a…')
  expect(clip('修正標題', 8)).toBe('修正標題')
  expect(clip('修正標題', 6)).toBe('修正…')
  expect(clip('🔴 red', 4)).toBe('🔴…')
  expect(clip('a title', 1)).toBe('')
  expect(clip('a title', -3)).toBe('')
  // In the font of an app, narrow characters leave room for more of them.
  expect(clip('illicit fill', 7, true)).toBe('illicit fill')
  expect(clip('illicit fill', 7)).toBe('illici…')
  expect(clip('MMMMMM', 7, true)).toBe('MMMM…')
  expect(clip('修正標題', 6, true)).toBe('修正…')
})

test('the band puts the badges of its lines in columns, a bot a line lacks as a gap', async ($, on) => {
  const runs: string[][] = []
  const other = {
    ...READY,
    bots: [
      { bot: 'codex', ready: true, waived: false, state: 'clean' },
      { bot: 'claude', ready: false, waived: false, state: 'waiting' },
    ],
    open_threads: [],
    checks: [],
    behind: true,
  }
  engine(on, runs, 0, {
    ready: READY,
    answer: argv =>
      argv[2] === 'ready' && argv[3] === 'owner/repo#7'
        ? { exitCode: 1, stdout: JSON.stringify(other), stderr: '' }
        : null,
  })
  await $.session.start({ cwd: '/', surface: 'terminal', isInteractive: true })
  await $.tool.call({ tool: 'Bash', command: 'rlp watch owner/repo#42' })
  await $.tool.call({ tool: 'Bash', command: 'rlp watch owner/repo#7' })
  await settle()

  const band = await $.ui.mount({ ...BAND, surface: 'terminal' })
  // A badge of one kind stands in one column in every line: the checks,
  // the merge state, then a bot by its name.
  expect((await band.find({ type: 'Text', text: /👀/ }))?.text).toBe('codex 👀 1')
  expect((await band.find({ type: 'Text', text: /codex ✓/ }))?.text).toBe('codex ✓')
  expect((await band.find({ type: 'Box', key: 'slot:bot:codex' }))?.text).toBe('codex 👀 1codex ✓')
  expect((await band.find({ type: 'Box', key: 'slot:status:1' }))?.text).toMatch(/^💬 1.*⏬/)
  // A bot a line lacks leaves a gap.
  expect((await band.find({ type: 'Box', key: 'slot:bot:claude' }))?.text).toBe(' claude ⏳')
  // What the signs mean shows under a badge on hover.
  const tip = await band.find({ type: 'Box', key: 'badge:status:1:owner/repo#42' })
  expect((tip?.children[1] as { props?: object } | undefined)?.props).toMatchObject({ position: 'absolute', display: 'none' })
  await band.unmount()
})

test('the columns of the band keep their order', () => {
  const line = (...slots: string[]) => slots.map(slot => ({ text: slot, slot }))
  expect(
    columns([
      line('status:0', 'bot:codex'),
      line('status:0', 'status:1', 'bot:claude', 'bot:codex'),
      [{ text: 'rlp: no token' }],
      line('status:0', 'bot:qodo'),
    ]),
  ).toEqual(['status:0', 'status:1', 'bot:codex', 'bot:claude', 'bot:qodo'])
})

test('a merged pull request leaves the band', { options: { keepMerged: '0' } }, async ($, on) => {
  const runs: string[][] = []
  const closed = new Set<string>()
  engine(on, runs, 0, { closed })
  await $.session.start({ cwd: '/', surface: 'terminal', isInteractive: true })
  await $.tool.call({ tool: 'Bash', command: 'rlp watch owner/repo#42' })
  await $.tool.call({ tool: 'Bash', command: 'rlp watch other/repo#5' })
  closed.add('owner/repo#42')
  await $.tool.call({ tool: 'Bash', command: 'rlp merge other/repo#5' })

  const band = await $.ui.mount({ ...BAND, surface: 'terminal' })
  expect(await band.find({ type: 'Text', text: /owner\/repo#42/ })).toBeUndefined()
  await band.unmount()
})

for (const surface of ['terminal', 'desktop'] as const) {
  test(`the pull requests of the pane line up (${surface})`, async ($, on) => {
    const closed = new Set<string>()
    const titles: Record<string, string> = { 'owner/repo#5': 'fix: 修正標題', 'owner/repo#42': 'feat: a title that is longer '.repeat(5) }
    engine(on, [], 0, {
      closed,
      answer: argv =>
        argv[2] === 'ready' && titles[argv[3] ?? ''] !== undefined && !closed.has(argv[3] ?? '')
          ? { exitCode: 1, stdout: JSON.stringify({ ...READY, title: titles[argv[3] ?? ''] }), stderr: '' }
          : null,
    })
    await $.session.start({ cwd: '/', surface, isInteractive: true })
    const prs = ['owner/repo#8', 'owner/repo#5', 'owner/repo#42']
    const call = async (pr: string) => {
      await $.tool.call({ tool: 'Bash', command: `rlp status ${pr}` })
      await settle()
    }
    for (const pr of prs) await call(pr)
    const ui = await $.ui.mount({ ...PANE, surface })
    const labels = async () =>
      Promise.all(prs.map(async pr => String((await ui.find({ type: 'Button', key: `pr:${pr}` }))?.props.label)))
    // In a terminal the buttons are exactly as wide as their column; in an
    // app the Box around them cuts what is too much.
    const column = async (columns: number) => {
      const widths = (await labels()).map(label => width(label, surface === 'desktop'))
      if (surface === 'terminal') expect(widths).toEqual([columns, columns, columns])
      else expect(widths.every(one => one > columns)).toBe(true)
    }
    await column(surface === 'terminal' ? 72 : 73)
    const cells = async (pr: string) => (await ui.find({ key: `line:${pr}` }))?.children.length
    // While nothing can be removed, no column stands empty for it.
    for (const pr of prs) expect(await cells(pr)).toBe(2)
    closed.add('owner/repo#8')
    await call('owner/repo#8')
    await column(surface === 'terminal' ? 70 : 69)
    for (const pr of prs) {
      expect(await cells(pr)).toBe(3)
      const line = (await ui.find({ key: `line:${pr}` }))?.text ?? ''
      expect(line).toMatch(/↗/)
      expect(line.includes('✕')).toBe(pr === 'owner/repo#8')
    }
    await ui.unmount()
  })
}

test('badges below the list say only what there is to say', async ($, on) => {
  const at = await ended($, on, ['owner/repo#5', 'owner/repo#42'], {
    answer: (argv: readonly string[]) =>
      argv[2] === 'ready' && argv[3] === 'owner/repo#42'
        ? { exitCode: 1, stdout: JSON.stringify(READY), stderr: '' }
        : null,
  })
  expect(await at.ui.find({ key: 'state:0' })).toBeDefined()
  // An ended one is named so by the list.
  await at.end('owner/repo#5')
  await at.ui.press({ key: 'pr:owner/repo#5' })
  expect(await at.showing()).toBe('owner/repo#5')
  expect(await at.ui.find({ key: 'state:0' })).toBeUndefined()
  await at.unmount()
})

// A session in which rlp named `prs`, with the pane open on the last one;
// pull requests in `closed` are merged, those in `dropped` closed without.
async function ended($: any, on: any, prs: string[], extra: object = {}) {
  const runs: string[][] = []
  const closed = new Set<string>()
  const dropped = new Set<string>()
  const clock = engine(on, runs, 1, { closed, dropped, ...extra })
  await $.session.start({ cwd: '/', surface: 'desktop', isInteractive: true })
  const call = async (pr: string) => {
    await $.tool.call({ tool: 'Bash', command: `rlp status ${pr}` })
    await settle()
  }
  for (const pr of prs) await call(pr)
  await open($)
  const end = async (pr: string, set = closed) => {
    set.add(pr)
    closed.add(pr)
    await call(pr)
  }
  const ui = await $.ui.mount({ ...PANE, surface: 'desktop' })
  const band = await $.ui.mount({ ...BAND, surface: 'desktop' })
  const label = async (n: number) =>
    trimmed((await ui.find({ type: 'Button', key: `pr:owner/repo#${n}` }))?.props.label)
  const showing = async () => shownIn(ui)
  const inBand = async (n: number) => (await band.find({ type: 'Link', text: `#${n}` })) !== undefined
  const unmount = async () => {
    await ui.unmount()
    await band.unmount()
  }

  return { runs, closed, dropped, clock, call, end, ui, band, label, showing, inBand, unmount }
}

test('a merged pull request stays until it is removed', async ($, on) => {
  const at = await ended($, on, ['owner/repo#5', 'owner/repo#6'])
  expect(await at.ui.find({ type: 'Button', key: 'remove:owner/repo#6' })).toBeUndefined()
  await at.end('owner/repo#6')
  // The band says only that it is merged.
  expect((await at.band.find({ type: 'Text', text: 'merged' }))?.props).toMatchObject({ bold: true })
  expect(await at.inBand(6)).toBe(true)
  // The open pane stays on it, on its findings, and lists it last.
  expect(await at.showing()).toBe('owner/repo#6')
  expect(await at.label(6)).toBe('#6 merged')
  // Its button to remove it stands in its own line, not in that of the open one.
  expect((await at.ui.find({ key: 'line:owner/repo#6' }))?.text).toMatch(/✕/)
  expect((await at.ui.find({ key: 'line:owner/repo#5' }))?.text).not.toMatch(/✕/)
  expect(await at.ui.find({ type: 'Text', text: 'rejected' })).toBeDefined()
  // Its bots have no switches.
  await at.ui.press({ key: 'tab:bots' })
  expect(await at.ui.find({ type: 'Text', text: 'ACTIVE' })).toBeDefined()
  expect(await at.ui.find({ type: 'Button', key: 'codex' })).toBeUndefined()
  expect(await at.ui.find({ type: 'Button', key: 'fold' })).toBeUndefined()
  // Hours later it is still there, and nothing of it was read again.
  at.runs.length = 0
  await at.clock.advance(2 * 3_600_000)
  await settle()
  expect(await at.inBand(6)).toBe(true)
  expect(aged(at.runs).some(read => read.startsWith('owner/repo#6'))).toBe(false)
  // Once removed, the next one takes its place, and it does not come back.
  await at.ui.press({ key: 'remove:owner/repo#6' })
  await settle()
  expect(await at.inBand(6)).toBe(false)
  expect(await at.showing()).toBe('owner/repo#5')
  await at.call('owner/repo#6')
  expect(await at.inBand(6)).toBe(false)
  expect(await at.label(6)).toBeUndefined()
  await at.unmount()
})

test('the band removes a merged pull request too', async ($, on) => {
  const at = await ended($, on, ['owner/repo#5', 'owner/repo#6'])
  // While nothing can be removed, no column stands empty for it.
  expect(await at.band.find({ key: 'remove' })).toBeUndefined()
  await at.end('owner/repo#6')
  expect((await at.band.find({ key: 'remove' }))?.children.length).toBe(2)
  expect((await at.band.find({ type: 'Button', key: 'remove:owner/repo#6' }))?.props).toMatchObject({ label: '✕', plain: true })
  expect(await at.band.find({ type: 'Button', key: 'remove:owner/repo#5' })).toBeUndefined()
  // It leaves the pane as well, which goes on to the next.
  expect(await at.showing()).toBe('owner/repo#6')
  await at.band.press({ key: 'remove:owner/repo#6' })
  await settle()
  expect(await at.inBand(6)).toBe(false)
  expect(await at.label(6)).toBeUndefined()
  expect(await at.showing()).toBe('owner/repo#5')
  expect(await at.band.find({ key: 'remove' })).toBeUndefined()
  await at.unmount()
})

test('a terminal draws the sign that removes in no color of a state', async ($, on) => {
  engine(on, [], 0, { closed: new Set(['owner/repo#42']) })
  await $.session.start({ cwd: '/', surface: 'terminal', isInteractive: true })
  await $.tool.call({ tool: 'Bash', command: 'rlp status owner/repo#42' })
  await settle()
  const band = await $.ui.mount({ ...BAND, surface: 'terminal' })
  expect((await band.find({ type: 'Button', key: 'remove:owner/repo#42' }))?.props).toMatchObject({ plain: true })
  expect((await band.find({ type: 'Text', text: '✕' }))?.props).toMatchObject({ color: 'subtle' })
  await band.press({ key: 'remove:owner/repo#42' })
  await settle()
  expect(await band.find({ type: 'Button', key: 'browse:owner/repo#42' })).toBeUndefined()
  await band.unmount()
})

const PAGE = 'https://github.com/owner/repo/pull/7'

for (const [platform, env, argv] of [
  ['macos', {}, ['open']],
  ['linux', { DISPLAY: ':0' }, ['xdg-open']],
  ['linux', { WAYLAND_DISPLAY: 'wayland-0' }, ['xdg-open']],
  ['windows', {}, ['rundll32', 'url.dll,FileProtocolHandler']],
  ['wsl', {}, ['rundll32.exe', 'url.dll,FileProtocolHandler']],
] as [string, Record<string, string>, string[]][]) {
  for (const surface of ['terminal', 'vscode'] as const) test(`a press opens the page of a pull request in the browser (${surface} ${platform} ${Object.keys(env)})`, async ($, on) => {
    const runs: string[][] = []
    const toasts: string[] = []
    engine(on, runs, 0, { info: { platform }, env, toasts, answer: ([program]) => (program === argv[0] ? DONE : null) })
    await $.session.start({ cwd: '/', surface, isInteractive: true })
    await open($)
    const ui = await $.ui.mount({ ...PANE, surface })
    await ui.press({ key: 'browse:owner/repo#7' })
    expect(runs).toContainEqual([...argv, PAGE])
    expect(toasts).toEqual([])
    await ui.unmount()
  })
}

// A plain click in a terminal never reaches a link, so what links in an app
// is a button there.
test('a terminal opens the pages of the band, the checks and the findings', async ($, on) => {
  const runs: string[][] = []
  const ready = {
    ...QUIET,
    title: 'feat: a title',
    checks: [
      { name: 'build', state: 'failure', url: 'https://run/1' },
      { name: 'odd', state: 'failure', url: 'file:///etc/hosts' },
    ],
  }
  engine(on, runs, 0, {
    info: { platform: 'macos' },
    ready,
    report: { ...REPORT, open: [OPEN] },
    answer: ([program]) => (program === 'open' ? DONE : null),
  })
  await $.session.start({ cwd: '/', surface: 'terminal', isInteractive: true })
  await open($)
  const pages = () => runs.filter(([program]) => program === 'open').map(argv => argv[1])

  const band = await $.ui.mount({ ...BAND, surface: 'terminal' })
  expect(await band.find({ type: 'Link', text: '#7' })).toBeUndefined()
  expect((await band.find({ type: 'Text', text: 'feat: a title' }))?.props).toMatchObject({ wrap: 'truncate-end' })
  await band.press({ key: 'browse:owner/repo#7' })
  await band.unmount()
  expect(pages()).toEqual([PAGE])

  const ui = await $.ui.mount({ ...PANE, surface: 'terminal' })
  await ui.press({ key: 'tab:checks' })
  await ui.press({ key: 'page:check:0' })
  expect(pages()).toEqual([PAGE, 'https://run/1'])
  // Only a web page goes to the program that opens it.
  expect((await ui.find({ type: 'Link', text: 'failed' }))?.props).toMatchObject({ href: 'file:///etc/hosts' })
  await ui.press({ key: 'tab:findings' })
  await ui.press({ key: 'page:finding:0' })
  expect(pages()).toEqual([PAGE, 'https://run/1', 'https://x/5'])
  await ui.unmount()
})

test('VS Code keeps the link of the band', async ($, on) => {
  engine(on, [], 0, { info: { platform: 'macos' } })
  await $.session.start({ cwd: '/', surface: 'vscode', isInteractive: true })
  await open($)
  const band = await $.ui.mount({ ...BAND, surface: 'vscode' })
  expect((await band.find({ type: 'Link', text: '#7' }))?.props).toMatchObject({ href: PAGE })
  await band.unmount()
})

for (const [how, answer] of [
  ['fails', { exitCode: 1, stdout: '', stderr: '' }],
  ['does not start', { deny: 'no such program' }],
] as [string, Answer | { deny: string }][]) {
  test(`a page shows its address when its program ${how}`, async ($, on) => {
    const toasts: string[] = []
    engine(on, [], 0, { toasts, answer: ([program]) => (program === 'open' ? answer : null) })
    await $.session.start({ cwd: '/', surface: 'vscode', isInteractive: true })
    await open($)
    const ui = await $.ui.mount({ ...PANE, surface: 'vscode' })
    await ui.press({ key: 'browse:owner/repo#7' })
    expect(toasts).toEqual([PAGE])
    await ui.unmount()
  })
}

for (const [where, surface, info, env] of [
  ['over SSH', 'vscode', { platform: 'macos' }, { SSH_CONNECTION: '10.0.0.2 1 10.0.0.1 22' }],
  ['without a screen', 'vscode', { platform: 'linux' }, {}],
  ['on a hosted server', 'desktop', { platform: 'linux', isHosted: true }, { DISPLAY: ':0' }],
  ['of a workspace elsewhere', 'desktop', { platform: 'macos', isWorkspaceRemote: true }, {}],
  ['on an unknown system', 'vscode', { platform: 'unknown' }, {}],
  ['on a system not told', 'vscode', {}, {}],
  ['on a phone', 'mobile', { platform: 'macos' }, {}],
  ['in a terminal over SSH', 'terminal', { platform: 'macos' }, { SSH_CONNECTION: '10.0.0.2 1 10.0.0.1 22' }],
  ['in a terminal without a screen', 'terminal', { platform: 'linux' }, {}],
] as [string, 'terminal' | 'vscode' | 'desktop' | 'mobile', object, Record<string, string>][]) {
  test(`a session ${where} links to the page of a pull request`, async ($, on) => {
    engine(on, [], 0, { info, env })
    await $.session.start({ cwd: '/', surface, isInteractive: true })
    await open($)
    const ui = await $.ui.mount({ ...PANE, surface })
    expect(await ui.find({ type: 'Button', key: 'browse:owner/repo#7' })).toBeUndefined()
    expect((await ui.find({ type: 'Link', text: /↗/ }))?.props).toMatchObject({ href: PAGE })
    await ui.unmount()
    const band = await $.ui.mount({ ...BAND, surface })
    expect((await band.find({ type: 'Link', text: '#7' }))?.props).toMatchObject({ href: PAGE })
    await band.unmount()
  })
}

// Holds back the bots and findings of pull requests from `start` on.
function heldRest() {
  let release = () => {}
  let held: Promise<void> | null = null

  return {
    hold: (argv: readonly string[]) => (argv[0] === 'rlp' && argv[3] !== undefined && argv[2] !== 'ready' ? held : null),
    start: () => (held = new Promise<void>(resolve => (release = resolve))),
    release: () => release(),
  }
}

test('a merge shows before the bots and findings of the open pane are read', async ($, on) => {
  const rest = heldRest()
  const at = await ended($, on, ['owner/repo#5', 'owner/repo#6'], { hold: rest.hold })
  rest.start()
  await at.end('owner/repo#6')
  expect(await at.band.find({ type: 'Text', text: 'merged' })).toBeDefined()
  expect(await at.label(6)).toBe('#6 merged')
  // The findings follow, read anew.
  expect(await at.ui.find({ type: 'Text', text: 'rejected' })).toBeUndefined()
  rest.release()
  await settle()
  expect(await at.ui.find({ type: 'Text', text: 'rejected' })).toBeDefined()
  expect(await at.label(6)).toBe('#6 merged')
  await at.unmount()
})

test('an open pull request keeps its bots while they are read again', async ($, on) => {
  const rest = heldRest()
  const at = await ended($, on, ['owner/repo#6'], { hold: rest.hold })
  await at.ui.press({ key: 'tab:bots' })
  rest.start()
  await at.call('owner/repo#6')
  expect(await at.ui.find({ type: 'Text', text: '4 reviews · 1 pending · 3 findings, 1 open' })).toBeDefined()
  rest.release()
  await settle()
  await at.unmount()
})

test('a merged pull request that does not stay gives way at once', { options: { keepMerged: '0' } }, async ($, on) => {
  const rest = heldRest()
  const at = await ended($, on, ['owner/repo#5', 'owner/repo#6'], { hold: rest.hold })
  rest.start()
  await at.end('owner/repo#6')
  expect(await at.inBand(6)).toBe(false)
  expect(await at.showing()).toBe('owner/repo#5')
  rest.release()
  await settle()
  expect(await at.inBand(6)).toBe(false)
  // The one that took its place is read in full.
  expect(at.runs).toContainEqual(['rlp', '--json', 'report', 'owner/repo#5', '--max-age', '120'])
  await at.unmount()
})

test('a pull request just found for the checkout shows before its bots are read', async ($, on) => {
  const rest = heldRest()
  engine(on, [], 0, { checkout: ['7', '8'], hold: rest.hold })
  await $.session.start({ cwd: '/', surface: 'desktop', isInteractive: true })
  await settle()
  rest.start()
  const opening = $.command.run({ command: 'rlp', args: '' } as never)
  await settle()
  const ui = await $.ui.mount({ ...PANE, surface: 'desktop' })
  expect(await shownIn(ui)).toBe('owner/repo#8')
  rest.release()
  await opening
  await settle()
  expect(await shownIn(ui)).toBe('owner/repo#8')
  await ui.unmount()
})

test('the last pull request can be removed too', async ($, on) => {
  const at = await ended($, on, ['owner/repo#5'])
  // Alone, it is listed too.
  expect(await at.label(5)).toBe('#5')
  await at.end('owner/repo#5', at.dropped)
  expect(await at.label(5)).toBe('#5 closed')
  await at.ui.press({ key: 'remove:owner/repo#5' })
  await settle()
  expect(await at.ui.find({ type: 'Text', text: 'No active pull request in this session' })).toBeDefined()
  await at.unmount()
})

test('a merged pull request leaves after the minutes set', { options: { keepMerged: '5' } }, async ($, on) => {
  const at = await ended($, on, ['owner/repo#5', 'owner/repo#6'])
  await at.end('owner/repo#6')
  await at.clock.advance(4 * 60_000)
  await settle()
  expect(await at.inBand(6)).toBe(true)
  await at.clock.advance(61_500)
  await settle()
  expect(await at.inBand(6)).toBe(false)
  expect(await at.showing()).toBe('owner/repo#5')
  // A later call of rlp does not bring it back.
  await at.call('owner/repo#6')
  expect(await at.inBand(6)).toBe(false)
  await at.unmount()
})

test('the option says how long merged pull requests stay', () => {
  expect(keepOf('0')).toBe(0)
  expect(keepOf(' 5 ')).toBe(300_000)
  expect(keepOf(5)).toBe(300_000)
  for (const option of ['manual', '', 'soon', '-1', '1.5', undefined]) expect(keepOf(option)).toBe(Infinity)
})

test('a pull request that is open again counts as open', async ($, on) => {
  const at = await ended($, on, ['owner/repo#5', 'owner/repo#6'])
  await at.end('owner/repo#6', at.dropped)
  await at.end('owner/repo#5', at.dropped)
  await at.ui.press({ key: 'remove:owner/repo#5' })
  // Whether it was still shown or removed.
  at.closed.clear()
  await at.call('owner/repo#6')
  await at.call('owner/repo#5')
  expect(await at.label(6)).toBe('#6')
  expect(await at.label(5)).toBe('#5')
  expect(await at.ui.find({ type: 'Button', key: 'remove:owner/repo#5' })).toBeUndefined()
  expect(await at.ui.find({ type: 'Button', key: 'remove:owner/repo#6' })).toBeUndefined()
  await at.unmount()
})

test('a failed read leaves a merged pull request as it was', async ($, on) => {
  let fails = false
  const answer = (argv: readonly string[]) =>
    fails && argv[2] === 'ready' ? { exitCode: 2, stdout: '', stderr: 'rlp: no access\n' } : null
  const at = await ended($, on, ['owner/repo#5'], { answer })
  await at.end('owner/repo#5')
  fails = true
  await at.call('owner/repo#5')
  expect(await at.label(5)).toBe('#5 merged')
  expect(await at.band.find({ type: 'Text', text: 'rlp: no access' })).toBeUndefined()
  await at.unmount()
})

test('the open pane reads the findings of a merged pull request again after that failed', async ($, on) => {
  let fails = false
  const answer = (argv: readonly string[]) =>
    fails && argv[2] === 'report' ? { exitCode: 2, stdout: '', stderr: 'rlp: no answer\n' } : null
  const at = await ended($, on, ['owner/repo#5', 'owner/repo#6'], { answer })
  fails = true
  await at.end('owner/repo#6')
  expect(await at.ui.find({ type: 'Text', text: 'rlp: no answer' })).toBeDefined()
  // Another one is still open, and the pane stays on the merged one.
  fails = false
  await at.clock.advance(3 * 60_000)
  await settle()
  expect(await at.showing()).toBe('owner/repo#6')
  expect(await at.ui.find({ type: 'Text', text: 'rlp: no answer' })).toBeUndefined()
  expect(await at.ui.find({ type: 'Text', text: 'rejected' })).toBeDefined()
  // Once read, it is left alone.
  at.runs.length = 0
  await at.clock.advance(10 * 60_000)
  await settle()
  expect(aged(at.runs).some(read => read.startsWith('owner/repo#6'))).toBe(false)
  await at.unmount()
})

test('a merged pull request chosen in the pane is read once', async ($, on) => {
  const at = await ended($, on, ['owner/repo#5', 'owner/repo#6'])
  await at.end('owner/repo#5')
  at.runs.length = 0
  await at.ui.press({ key: 'pr:owner/repo#5' })
  await settle()
  expect(at.runs).toContainEqual(['rlp', '--json', 'report', 'owner/repo#5', '--max-age', '86400'])
  await at.ui.press({ key: 'pr:owner/repo#6' })
  await settle()
  at.runs.length = 0
  await at.ui.press({ key: 'pr:owner/repo#5' })
  await settle()
  expect(at.runs).toEqual([])
  await at.unmount()
})

test('the pull request of the checkout stays once merged, and a new one joins', async ($, on) => {
  const closed = new Set<string>()
  const checkout = ['7']
  const clock = engine(on, [], 0, { closed, checkout })
  await $.session.start({ cwd: '/', surface: 'desktop', isInteractive: true })
  await settle()
  closed.add('owner/repo#7')
  await clock.advance(135_000)
  await settle()
  const band = await $.ui.mount({ ...BAND, surface: 'desktop' })
  const names = async () => [
    (await band.find({ type: 'Link', text: '#7' })) !== undefined,
    (await band.find({ type: 'Link', text: '#8' })) !== undefined,
  ]
  expect(await names()).toEqual([true, false])
  checkout[0] = '8'
  await clock.advance(135_000)
  await settle()
  expect(await names()).toEqual([true, true])
  await band.unmount()
})

test('merged and removed pull requests come back as such after a resume', { options: { keepMerged: '5' } }, async ($, on) => {
  const runs: string[][] = []
  const part = { prs: ['owner/repo#4'], ended: { 'owner/repo#5': -240_000 }, removed: ['owner/repo#6'], at: 1 }
  const store = new Map<string, unknown>([['named', { s1: part }]])
  const closed = new Set(['owner/repo#5', 'owner/repo#6'])
  const clock = engine(on, runs, 0, { store, closed })
  await $.session.start({ cwd: '/', surface: 'desktop', isInteractive: true })
  await settle()
  const band = await $.ui.mount({ ...BAND, surface: 'desktop' })
  const shows = async (n: number) => (await band.find({ type: 'Link', text: `#${n}` })) !== undefined
  expect([await shows(4), await shows(5), await shows(6)]).toEqual([true, true, false])
  expect(await band.find({ type: 'Text', text: 'merged' })).toBeDefined()
  expect(aged(runs).some(read => read.startsWith('owner/repo#6'))).toBe(false)
  // Its time went on.
  await clock.advance(61_500)
  await settle()
  expect(await shows(5)).toBe(false)
  expect((store.get('named') as any).s1).toMatchObject({
    prs: ['owner/repo#4'],
    ended: {},
    removed: ['owner/repo#6', 'owner/repo#5'],
  })
  await band.unmount()
})

test('without a pull request the band stays empty', async ($, on) => {
  const runs: string[][] = []
  engine(on, runs, 1)
  await $.session.start({ cwd: '/', surface: 'terminal', isInteractive: true })
  const band = await $.ui.mount({ ...BAND, surface: 'terminal' })
  expect(await band.find({ type: 'Text' })).toBeUndefined()
  await band.unmount()
})

test('the band says when the bots of a pull request can not be read', async ($, on) => {
  const runs: string[][] = []
  engine(on, runs, 0, {
    ready: { ...READY, bots: [] },
    answer: argv =>
      argv.includes('x/y#9') ? { exitCode: 2, stdout: '', stderr: 'rlp: no access\n' } : null,
  })
  await $.session.start({ cwd: '/', surface: 'terminal', isInteractive: true })
  await $.tool.call({ tool: 'Bash', command: 'rlp status x/y#9' })
  await $.tool.call({ tool: 'Bash', command: 'rlp status a/b#1' })
  const band = await $.ui.mount({ ...BAND, surface: 'terminal' })
  expect(await band.find({ type: 'Text', text: 'x/y#9' })).toBeDefined()
  expect(await band.find({ type: 'Text', text: 'rlp: no access' })).toBeDefined()
  expect(await band.find({ type: 'Text', text: 'checks 🟡 1' })).toBeDefined()
  await band.unmount()
})

test('when every pull request is closed, the pane still lists the bots', async ($, on) => {
  const runs: string[][] = []
  engine(on, runs, 0, { closed: new Set(['owner/repo#7']) })
  await $.session.start({ cwd: '/', surface: 'desktop', isInteractive: true })
  await open($)
  const ui = await $.ui.mount({ ...PANE, surface: 'desktop' })
  expect((await ui.find({ type: 'Text', text: /pull request in this session/ }))?.text).toBe(
    'No active pull request in this session',
  )
  expect(runs).toContainEqual(['rlp', '--json', 'bots'])
  expect(await ui.find({ type: 'Button', key: 'codex' })).toBeDefined()
  await ui.unmount()
})

test('the state of a pull request and its bots has a color', async () => {
  const ready = { ...READY, bots: [], open_threads: [], checks: [] }
  const entry = { list: null, listError: null, error: null, report: null, reportError: null }
  expect(merge({ ...ready, ready: true })).toEqual([{ text: '✓ ready', color: 'success' }])
  expect(merge(ready)).toEqual([])
  const blocked: any = {
    ...ready,
    checks: [
      { name: 'a', state: 'failure' },
      { name: 'b', state: 'failure' },
      { name: 'c', state: 'pending' },
    ],
    passed: [{ name: 'd', state: 'success' }, { name: 'e', state: 'success', skipped: true }],
    open_threads: [{}],
    conflict: true,
    behind: true,
  }
  // The band says it by signs, the pane in words.
  expect(merge(blocked).map(part => [part.text, part.color])).toEqual([['💥 ⏬ 💬 1', 'error']])
  expect(merge(blocked, true).map(part => [part.text, part.color])).toEqual([
    ['💥 conflict with its base', 'error'],
    ['⏬ behind its base', 'warning'],
    ['💬 1 open thread', 'error'],
  ])
  expect(merge({ ...ready, behind: true })[0]?.color).toBe('warning')
  // A thread of a bot is a finding, not one of a person.
  expect(merge({ ...ready, open_threads: [{ bot: 'codex' }], bots: [{ bot: 'codex', ready: false, waived: false, state: 'findings' }] } as never)).toEqual([])
  const parts = line({ ...entry, ready: blocked } as never)
  expect(parts[0]).toMatchObject({ text: 'checks 🔴 2  🟡 1  🟢 1', color: 'error', slot: 'status:0' })
  expect(line({ ...entry, ready: { ...ready, checks: [{ name: 'c', state: 'pending' }] } } as never)[0]?.color).toBe('warning')
  expect(line({ ...entry, ready: { ...ready, passed: [{ name: 'd', state: 'success' }] } } as never)[0]?.color).toBe('success')
  expect(line({ ...entry, ready: null })).toEqual([{ text: '…', slot: 'status:0' }])
  const bot = (state: string, waived = false) => ({ bot: 'codex', ready: false, waived, state })
  expect(brief(bot('clean'), 0)).toEqual({ text: 'codex ✓', color: 'success' })
  expect(brief(bot('findings'), 2)).toEqual({ text: 'codex ✗ 2', color: 'error' })
  expect(brief(bot('findings'), 0)).toEqual({ text: 'codex ✓', color: 'success' })
  expect(brief(bot('quota'), 0)).toEqual({ text: 'codex ⏸', color: 'error' })
  expect(brief(bot('declined'), 0).text).toBe('codex 🚫')
  expect(brief(bot('waiting', true), 0)).toEqual({ text: 'codex ⏳ (waived)', color: 'subtle' })
  expect(brief({ ...bot('new'), bot: 'qodo' }, 0)).toEqual({ text: 'qodo new', color: undefined })
  expect(brief({ ...bot('clean'), passes: 1, needed: 2 }, 0).text).toBe('codex ✓ 1/2')
  expect(brief({ ...bot('clean'), ready: true, passes: 2, needed: 2 }, 0).text).toBe('codex ✓')
  // The pane names the last review of the head: clean, the findings still
  // open, or resolved; the counts after it are of the whole pull request.
  const rounds = { clean: 0, findings: 1, quota: 0, error: 0, declined: 0, pending: 0 }
  const said = (state: string, open: number, active = 'on') =>
    row({
      bot: 'codex',
      active,
      can_request: true,
      review: { state, rounds, findings: { total: 2, open } },
    } as never)
  expect(said('clean', 0)[2]).toEqual({ text: 'clean', color: 'success' })
  expect(said('findings', 2).slice(1, 3)).toEqual([{ text: '✗', color: 'error' }, { text: '2 open', color: 'error' }])
  expect(said('findings', 0)[2]).toEqual({ text: 'resolved', color: 'success' })
  expect(said('quota', 0)[2]?.text).toBe('over quota')
  expect(said('clean', 0)[3]?.text).toBe('1 review · 2 findings, 0 open')
  // A bot that is off shows its last review, in grey, without the counts.
  expect(said('clean', 0, 'off')).toEqual([
    { text: 'codex', color: 'subtle' },
    { text: '✓', color: 'subtle' },
    { text: 'clean', color: 'subtle' },
  ])
  expect(prTone({ ...entry, ready: { ...ready, ready: true } })).toBe('success')
  expect(prTone({ ...entry, ready: { ...ready, conflict: true } })).toBe('error')
  expect(prTone({ ...entry, ready })).toBe('warning')
})

test('a bot that will not review shows by its sign in its own column', () => {
  const entry = { list: null, listError: null, error: null, report: null, reportError: null }
  const bot = (name: string, state: string, more = {}) => ({ bot: name, ready: false, waived: false, state, ...more })
  const parts = line({ ...entry, ready: { ...READY, ready: false, bots: [bot('claude', 'declined'), bot('codex', 'error')], open_threads: [], checks: [] } as never })
  expect(parts.map(part => [part.text, part.slot])).toEqual([
    ['claude 🚫', 'bot:claude'],
    ['codex ❗', 'bot:codex'],
  ])
  expect(prTone({ ...entry, ready: { ...READY, ready: false, bots: [bot('claude', 'declined')], open_threads: [], checks: [] } as never })).toBe('warning')
})

test('a bot clean with the head but with an open thread shows a cross', () => {
  const entry = { list: null, listError: null, error: null, report: null, reportError: null }
  const bot = { bot: 'codex', ready: false, waived: false, state: 'clean' }
  const parts = line({ ...entry, ready: { ...READY, bots: [bot], open_threads: [{ bot: 'codex' }], checks: [] } as never })
  expect(parts.find(part => part.slot === 'bot:codex')).toMatchObject({ text: 'codex ✗ 1', color: 'error' })
})

test('a readiness rlp can no longer read is not shown', async ($, on) => {
  const runs: string[][] = []
  let fail = false
  engine(on, runs, 0, {
    ready: { ...READY, ready: true, checks: [] },
    answer: argv => (fail && argv[2] === 'ready' ? { exitCode: 2, stdout: '', stderr: 'rlp: timeout\n' } : null),
  })
  await $.session.start({ cwd: '/', surface: 'terminal', isInteractive: true })
  await $.tool.call({ tool: 'Bash', command: 'rlp status owner/repo#42' })
  const band = await $.ui.mount({ ...BAND, surface: 'terminal' })
  // A badge is its text on a box of its color, which VS Code draws too.
  expect((await band.find({ type: 'Text', text: '✓ ready' }))?.props).toMatchObject({ color: 'inverseText', bold: true })
  expect((await band.find({ type: 'Box', key: 'badge:status:1:owner/repo#42' }))?.props).toMatchObject({ backgroundColor: 'success' })
  fail = true
  await $.tool.call({ tool: 'Bash', command: 'rlp status owner/repo#42' })
  expect(await band.find({ type: 'Text', text: '✓ ready' })).toBeUndefined()
  expect((await band.find({ type: 'Text', text: 'rlp: timeout' }))?.props).toMatchObject({ color: 'error' })
  await band.unmount()
})

test('the band keeps what it read while rlp does not start, as in a removed worktree', async ($, on) => {
  const runs: string[][] = []
  let gone = false
  engine(on, runs, 0, {
    ready: { ...READY, ready: true, checks: [] },
    answer: argv => (gone && argv[0] === 'rlp' ? { deny: 'spawn rlp ENOENT' } : null),
  })
  await $.session.start({ cwd: '/', surface: 'terminal', isInteractive: true })
  await $.tool.call({ tool: 'Bash', command: 'rlp merge owner/repo#42' })
  const band = await $.ui.mount({ ...BAND, surface: 'terminal' })
  expect(await band.find({ type: 'Text', text: '✓ ready' })).toBeDefined()
  gone = true
  await $.tool.call({ tool: 'Bash', command: 'rlp status owner/repo#42' })
  await settle()
  expect(await band.find({ type: 'Text', text: '✓ ready' })).toBeDefined()
  expect(await band.find({ type: 'Text', text: /ENOENT/ })).toBeUndefined()
  await band.unmount()
})

test('a read that runs out of time shows so, not the state read before', async ($, on) => {
  const runs: string[][] = []
  let slow = false
  engine(on, runs, 0, {
    ready: { ...READY, ready: true, checks: [] },
    answer: argv => (slow && argv[0] === 'rlp' ? { deny: 'rlp timed out' } : null),
  })
  await $.session.start({ cwd: '/', surface: 'terminal', isInteractive: true })
  await $.tool.call({ tool: 'Bash', command: 'rlp status owner/repo#42' })
  const band = await $.ui.mount({ ...BAND, surface: 'terminal' })
  expect(await band.find({ type: 'Text', text: '✓ ready' })).toBeDefined()
  slow = true
  await $.tool.call({ tool: 'Bash', command: 'rlp status owner/repo#42' })
  await settle()
  expect(await band.find({ type: 'Text', text: '✓ ready' })).toBeUndefined()
  expect((await band.find({ type: 'Text', text: /timed out/ }))?.props).toMatchObject({ color: 'error' })
  await band.unmount()
})

test('a pull request never read shows why rlp does not start', async ($, on) => {
  const runs: string[][] = []
  engine(on, runs, 0, {
    answer: argv => (argv[0] === 'rlp' ? { deny: 'spawn rlp ENOENT' } : null),
  })
  await $.session.start({ cwd: '/', surface: 'terminal', isInteractive: true })
  await $.tool.call({ tool: 'Bash', command: 'rlp status owner/repo#42' })
  const band = await $.ui.mount({ ...BAND, surface: 'terminal' })
  expect((await band.find({ type: 'Text', text: /ENOENT/ }))?.props).toMatchObject({ color: 'error' })
  await band.unmount()
})

test('the band shows what rlp watch read last, and asks for the bots only for the pane', async ($, on) => {
  const runs: string[][] = []
  const opened: string[] = []
  engine(on, runs, 0, { opened })
  await $.session.start({ cwd: '/', surface: 'terminal', isInteractive: true })
  await $.tool.call({ tool: 'Bash', command: 'rlp watch owner/repo#42' })
  await settle()
  expect(runs).toContainEqual(['rlp', '--json', 'ready', 'owner/repo#42', '--max-age', '120'])
  expect(runs).not.toContainEqual(['rlp', '--json', 'bots', 'owner/repo#42', '--max-age', '120'])

  await open($)
  expect(runs).toContainEqual(['rlp', '--json', 'bots', 'owner/repo#42', '--max-age', '120'])
  const pane = await $.ui.mount({ ...PANE, surface: 'terminal' })
  // A switch takes what rlp read lately too: rlp works the readiness out
  // anew from it, for the bots now active.
  runs.length = 0
  await pane.press({ key: 'codex' })
  await settle()
  expect(runs).toContainEqual(['rlp', '--json', 'ready', 'owner/repo#42', '--max-age', '120'])
  expect(runs).not.toContainEqual(['rlp', '--json', 'ready', 'owner/repo#42'])
  await pane.unmount()

  // Closed, the pane no longer asks.
  opened.length = 0
  runs.length = 0
  await $.tool.call({ tool: 'Bash', command: 'rlp status owner/repo#42' })
  await settle()
  expect(runs).toContainEqual(['rlp', '--json', 'ready', 'owner/repo#42', '--max-age', '120'])
  expect(runs).not.toContainEqual(['rlp', '--json', 'bots', 'owner/repo#42', '--max-age', '120'])
})

test('the band reads anew once rlp stamps a shown pull request, else when it grew old', async ($, on) => {
  const runs: string[][] = []
  const stamp = '/store/github/owner__repo__42.stamp'
  const stats = new Map([[stamp, 1]])
  const clock = engine(on, runs, 0, { ready: { ...READY, stamp }, stats })
  const asked = async (ms: number) => {
    runs.length = 0
    await clock.advance(ms)
    await settle()

    return runs.some(run => run[2] === 'ready')
  }
  await $.session.start({ cwd: '/', surface: 'terminal', isInteractive: true })
  await $.tool.call({ tool: 'Bash', command: 'rlp watch owner/repo#42' })
  await settle()
  // The first look at a stamp reads once more, as rlp may have kept
  // something since; then the band reads only on a change.
  expect(await asked(1_500)).toBe(true)
  expect(await asked(1_500)).toBe(false)

  // A command of rlp kept something: the band reads at once, from the cache.
  stats.set(stamp, 2)
  expect(await asked(1_500)).toBe(true)
  expect(runs).toContainEqual(['rlp', '--json', 'ready', 'owner/repo#42', '--max-age', '120'])
  // A stamp that went away counts as a change too.
  stats.delete(stamp)
  expect(await asked(1_500)).toBe(true)

  // Without a change, the band reads again only once what it read last, at
  // 6 s, is 130 s old: older than what rlp takes from its cache.
  expect(await asked(127_500)).toBe(false)
  expect(await asked(1_500)).toBe(false)
  expect(await asked(1_500)).toBe(true)
})

// The pull requests rlp read the readiness of, each with the age it took.
function aged(runs: string[][]): string[] {
  return runs.filter(run => run[2] === 'ready').map(run => `${run[3]} ${run[5]}`)
}

const ANY = '315360000'

test('many pull requests nobody touches are only looked at every five minutes', async ($, on) => {
  const runs: string[][] = []
  const clock = engine(on, runs)
  await $.session.start({ cwd: '/', surface: 'terminal', isInteractive: true })
  for (let n = 1; n <= 20; n++) await $.tool.call({ tool: 'Bash', command: `rlp status owner/repo#${n}` })
  await settle()
  runs.length = 0
  // Only the one the pane would show grows old at first.
  for (let n = 0; n < 2; n++) {
    await clock.advance(135_000)
    await settle()
  }
  expect(new Set(aged(runs))).toEqual(new Set(['owner/repo#20 120']))
  // Of the others, rlp takes what it keeps, but for the state.
  for (let n = 0; n < 2; n++) {
    await clock.advance(135_000)
    await settle()
  }
  const others = aged(runs).filter(run => !run.startsWith('owner/repo#20 '))
  expect(others.sort()).toEqual(Array.from({ length: 19 }, (_, n) => `owner/repo#${n + 1} ${ANY}`).sort())
  expect(aged(runs).length - others.length).toBeLessThanOrEqual(4)
  expect(runs.some(run => run[0] === 'gh')).toBe(false)

  // A refresh of all takes what rlp keeps of the others, however old.
  runs.length = 0
  await $.tool.call({ tool: 'Bash', command: 'rlp bots' })
  await settle()
  expect(aged(runs)).toContain('owner/repo#20 120')
  expect(aged(runs)).toContain(`owner/repo#1 ${ANY}`)
  expect(aged(runs)).not.toContain('owner/repo#1 120')
})

test('a pull request merged without rlp shows so within minutes', async ($, on) => {
  const runs: string[][] = []
  const closed = new Set<string>()
  const clock = engine(on, runs, 0, { closed })
  await $.session.start({ cwd: '/', surface: 'terminal', isInteractive: true })
  await $.tool.call({ tool: 'Bash', command: 'rlp status owner/repo#61' })
  await $.tool.call({ tool: 'Bash', command: 'rlp status owner/repo#62' })
  await settle()
  const band = await $.ui.mount({ ...BAND, surface: 'terminal' })
  const merged = { type: 'Text', text: /merged/ } as const
  expect(await band.find(merged)).toBeUndefined()

  // On the website: no command of rlp tells of it.
  closed.add('owner/repo#61')
  await clock.advance(315_000)
  await settle()
  expect(await band.find(merged)).toBeDefined()

  // It ended, so it is not looked at again.
  runs.length = 0
  await clock.advance(315_000)
  await settle()
  expect(aged(runs).some(run => run.startsWith('owner/repo#61 '))).toBe(false)
  await band.unmount()
})

test('a stamp has only its own pull request read', async ($, on) => {
  const runs: string[][] = []
  const stamp = (n: string) => `/store/github/owner__repo__${n}.stamp`
  const stats = new Map([[stamp('51'), 1], [stamp('52'), 1]])
  const clock = engine(on, runs, 0, {
    stats,
    answer: argv =>
      argv[2] === 'ready'
        ? { exitCode: 1, stdout: JSON.stringify({ ...READY, stamp: stamp(argv[3]?.split('#')[1] ?? '') }), stderr: '' }
        : null,
  })
  await $.session.start({ cwd: '/', surface: 'terminal', isInteractive: true })
  await $.tool.call({ tool: 'Bash', command: 'rlp status owner/repo#51' })
  await $.tool.call({ tool: 'Bash', command: 'rlp status owner/repo#52' })
  await settle()
  await clock.advance(1_500)
  await settle()
  runs.length = 0
  stats.set(stamp('51'), 2)
  await clock.advance(1_500)
  await settle()
  expect(aged(runs)).toEqual([`owner/repo#51 ${ANY}`])
})

test('a slow read of a pull request counts after a later one of another', async ($, on) => {
  const runs: string[][] = []
  let release = () => {}
  const held = new Promise<void>(resolve => (release = resolve))
  engine(on, runs, 0, {
    ready: { ...READY, ready: true, checks: [] },
    hold: argv => (argv[3] === 'owner/repo#61' ? held : null),
  })
  await $.session.start({ cwd: '/', surface: 'terminal', isInteractive: true })
  await $.tool.call({ tool: 'Bash', command: 'rlp status owner/repo#61' })
  await $.tool.call({ tool: 'Bash', command: 'rlp status owner/repo#62' })
  await settle()
  const band = await $.ui.mount({ ...BAND, surface: 'terminal' })
  expect(await band.find({ type: 'Box', key: 'badge:status:1:owner/repo#62' })).toBeDefined()
  expect(await band.find({ type: 'Box', key: 'badge:status:1:owner/repo#61' })).toBeUndefined()
  release()
  await settle()
  expect(await band.find({ type: 'Box', key: 'badge:status:1:owner/repo#61' })).toBeDefined()
  expect(await band.find({ type: 'Box', key: 'badge:status:1:owner/repo#62' })).toBeDefined()
  await band.unmount()
})

test('a slow refresh does not bring back a pull request of the checkout that a later one found closed', { options: { keepMerged: '0' } }, async ($, on) => {
  const closed = new Set<string>()
  let release = () => {}
  const held = new Promise<void>(resolve => (release = resolve))
  let reads = 0
  engine(on, [], 0, { closed, hold: argv => (argv[2] === 'ready' && ++reads === 1 ? held : null) })
  await $.session.start({ cwd: '/', surface: 'terminal', isInteractive: true })
  await settle()
  expect(reads).toBe(1)
  closed.add('owner/repo#7')
  await $.tool.call({ tool: 'Bash', command: 'rlp merge owner/repo#7' })
  await settle()
  const band = await $.ui.mount({ ...BAND, surface: 'terminal' })
  expect(await band.find({ type: 'Text', text: /#7/ })).toBeUndefined()
  release()
  await settle()
  expect(await band.find({ type: 'Text', text: /#7/ })).toBeUndefined()
  await band.unmount()
})

test('at the rate limit of GitHub the band keeps its state, says so and waits for the reset', async ($, on) => {
  const runs: string[][] = []
  let until: string | null = null
  const clock = engine(on, runs, 0, {
    ready: { ...READY, ready: true, checks: [] },
    answer: argv =>
      until !== null && argv[2] === 'ready'
        ? { exitCode: 2, stdout: '', stderr: `rlp: API rate limit exceeded; the limit resets at ${until}\n` }
        : null,
  })
  await $.session.start({ cwd: '/', surface: 'terminal', isInteractive: true })
  await $.tool.call({ tool: 'Bash', command: 'rlp status owner/repo#71' })
  await $.tool.call({ tool: 'Bash', command: 'rlp status owner/repo#72' })
  await settle()
  const band = await $.ui.mount({ ...BAND, surface: 'terminal' })
  const told = { type: 'Text', text: /GitHub API limit reached, reading again at \d\d:\d\d$/ } as const
  expect(await band.find(told)).toBeUndefined()

  until = new Date(clock.now() + 1_200_000).toISOString()
  await $.tool.call({ tool: 'Bash', command: 'rlp bots' })
  await settle()
  expect((await band.find(told))?.props).toMatchObject({ color: 'warning' })
  expect(await band.find({ type: 'Box', key: 'badge:status:1:owner/repo#71' })).toBeDefined()
  expect(await band.find({ type: 'Box', key: 'badge:status:1:owner/repo#72' })).toBeDefined()
  expect(await band.find({ type: 'Text', text: /rate limit/ })).toBeUndefined()

  // Until the reset the band reads nothing, also after a call of rlp.
  runs.length = 0
  await clock.advance(600_000)
  await settle()
  expect(aged(runs)).toEqual([])
  await $.tool.call({ tool: 'Bash', command: 'rlp status owner/repo#72' })
  await settle()
  expect(aged(runs)).toEqual([])

  // Then it reads all once, since any may have changed in between.
  until = null
  runs.length = 0
  await clock.advance(605_000)
  await settle()
  expect(aged(runs)).toContain('owner/repo#72 120')
  expect(aged(runs)).toContain(`owner/repo#71 ${ANY}`)
  expect(await band.find(told)).toBeUndefined()
  await band.unmount()
})

test('the open pane keeps the bots and findings a rate limit kept from being read', async ($, on) => {
  const runs: string[][] = []
  let limited = false
  engine(on, runs, 0, {
    answer: argv =>
      limited && argv[3] === 'owner/repo#81' && argv[2] !== 'ready'
        ? { exitCode: 2, stdout: '', stderr: 'rlp: API rate limit exceeded; the limit resets at 2001-01-01T00:00:00Z\n' }
        : null,
  })
  await $.session.start({ cwd: '/', surface: 'terminal', isInteractive: true })
  await $.tool.call({ tool: 'Bash', command: 'rlp status owner/repo#81' })
  await open($)
  limited = true
  await $.tool.call({ tool: 'Bash', command: 'rlp status owner/repo#81' })
  await settle()
  const pane = await $.ui.mount({ ...PANE, surface: 'terminal' })
  expect(await pane.find({ key: 'codex' })).toBeDefined()
  expect(await pane.find({ type: 'Text', text: /rate limit/ })).toBeUndefined()
  await pane.unmount()
})

test('the pane waits for the bots it has not read yet', async ($, on) => {
  const runs: string[][] = []
  engine(on, runs)
  await $.session.start({ cwd: '/', surface: 'terminal', isInteractive: true })
  await $.tool.call({ tool: 'Bash', command: 'rlp watch owner/repo#42' })
  const pane = await $.ui.mount({ ...PANE, surface: 'terminal' })
  expect((await pane.find({ type: 'Text', text: /^…$/ }))?.text).toBe('…')
  await pane.unmount()
})

test('the pane shows which bot is on before GitHub answers, and the bot a press switches', async ($, on) => {
  const runs: string[][] = []
  let release = () => {}
  const github = new Promise<void>(resolve => (release = resolve))
  let finish = () => {}
  const switching = new Promise<void>(resolve => (finish = resolve))
  engine(on, runs, 0, {
    hold: argv =>
      argv[2] === 'bots' && argv[3] === 'me/repo#42' ? github : argv[1] === 'bots' && argv[2] === 'off' ? switching : null,
  })
  await $.session.start({ cwd: '/', surface: 'terminal', isInteractive: true })
  await $.tool.call({ tool: 'Bash', command: 'rlp watch me/repo#42' })
  await open($)
  const pane = await $.ui.mount({ ...PANE, surface: 'terminal' })
  expect((await pane.find({ type: 'Button', key: 'codex' }))?.props).toMatchObject({ label: 'turn off' })
  expect(await pane.find({ type: 'Text', text: 'reading the reviews from GitHub…' })).toBeDefined()
  const pressed = pane.press({ key: 'codex' })
  await settle()
  expect(await pane.find({ type: 'Text', text: 'switching…' })).toBeDefined()
  finish()
  release()
  await pressed
  await settle()
  expect(await pane.find({ type: 'Text', text: 'switching…' })).toBeUndefined()
  await pane.unmount()
})

test('the pane shows where the state of each bot comes from, and the warnings', async ($, on) => {
  const runs: string[][] = []
  const bots = LIST.bots.map((bot, i) => ({ ...bot, label: i === 0 }))
  const warnings = ['rlp:codex:off switches off codex, which the pull request waits for otherwise']
  engine(on, runs, 0, { list: { ...LIST, source: 'repo', bots, warnings } })
  await $.session.start({ cwd: '/', surface: 'terminal', isInteractive: true })
  await $.tool.call({ tool: 'Bash', command: 'rlp watch me/repo#42' })
  await open($)
  await settle()
  const pane = await $.ui.mount({ ...PANE, surface: 'terminal' })
  expect(await pane.find({ type: 'Text', text: 'label' })).toBeDefined()
  await pane.press({ key: 'fold' })
  expect(await pane.find({ type: 'Text', text: 'repo' })).toBeDefined()
  expect((await pane.find({ type: 'Text', text: `⚠ ${warnings[0]}` }))?.props).toMatchObject({ color: 'warning' })
  await pane.unmount()
})

test('the pane of a pull request of the checkout shows the bots its labels switch', async ($, on) => {
  const runs: string[][] = []
  const pull = { ...LIST, bots: LIST.bots.map(bot => (bot.bot === 'codex' ? { ...bot, active: 'off', label: true } : bot)) }
  engine(on, runs, 0, {
    answer: argv =>
      argv[2] === 'bots' && argv[3] === 'me/repo#42' ? { exitCode: 0, stdout: JSON.stringify(pull), stderr: '' } : null,
  })
  await $.session.start({ cwd: '/', surface: 'terminal', isInteractive: true })
  await $.tool.call({ tool: 'Bash', command: 'rlp watch me/repo#42' })
  await open($)
  await settle()
  const pane = await $.ui.mount({ ...PANE, surface: 'terminal' })
  await settle()
  await pane.press({ key: 'fold' })
  await settle()
  expect((await pane.find({ type: 'Button', key: 'codex' }))?.props).toMatchObject({ label: 'turn on' })
  await pane.unmount()
})

test('a bot of no list says so', async ($, on) => {
  const runs: string[][] = []
  engine(on, runs, 0, { list: { ...LIST, source: 'default' } })
  await $.session.start({ cwd: '/', surface: 'terminal', isInteractive: true })
  await $.tool.call({ tool: 'Bash', command: 'rlp watch me/repo#42' })
  await open($)
  await settle()
  const pane = await $.ui.mount({ ...PANE, surface: 'terminal' })
  expect(await pane.find({ type: 'Text', text: '–' })).toBeDefined()
  await pane.unmount()
})

test('a readiness that is no JSON is shown as an error', async ($, on) => {
  const runs: string[][] = []
  engine(on, runs, 0, {
    answer: argv => (argv[2] === 'ready' ? { exitCode: 1, stdout: 'oops', stderr: '' } : null),
  })
  await $.session.start({ cwd: '/', surface: 'terminal', isInteractive: true })
  await $.tool.call({ tool: 'Bash', command: 'rlp watch owner/repo#42' })
  const band = await $.ui.mount({ ...BAND, surface: 'terminal' })
  expect(await band.find({ type: 'Text', text: 'rlp exited with 1' })).toBeDefined()
  await band.unmount()
})

test('the pane reads the findings anew of a pull request merged while it was closed', async ($, on) => {
  const runs: string[][] = []
  const closed = new Set<string>()
  const report = { ...REPORT, open: [] as object[] }
  const opened: string[] = []
  engine(on, runs, 1, { closed, report, opened })
  await $.session.start({ cwd: '/', surface: 'desktop', isInteractive: true })
  await $.tool.call({ tool: 'Bash', command: 'rlp watch owner/repo#42' })
  await open($)
  await settle()
  opened.length = 0
  // A finding comes in, then the merge, and only the band reads.
  report.open = [OPEN]
  closed.add('owner/repo#42')
  await $.tool.call({ tool: 'Bash', command: 'rlp status owner/repo#42' })
  await settle()
  await open($)
  await settle()
  const ui = await $.ui.mount({ ...PANE, surface: 'desktop' })
  expect(await ui.find({ type: 'Link', text: /c\.rs/ })).toBeDefined()
  await ui.unmount()
})

test('a switch shows at once in the pull request it was made for', () => {
  const list = { ...LIST, bots: LIST.bots.map(bot => ({ ...bot, active: 'on' as const })) }
  const entries = { 'x/y#9': { list }, 'x/y#8': { list: null }, 'a/b#1': { list } } as never
  const after = flipped(entries, { pr: 'x/y#9', bot: 'codex', verb: 'off' }) as Record<string, { list: typeof list | null }>
  expect(after['x/y#9']?.list?.bots.find(bot => bot.bot === 'codex')?.active).toBe('off')
  expect(after['x/y#9']?.list?.bots.find(bot => bot.bot === 'sourcery')?.active).toBe('on')
  expect(after['x/y#8']?.list).toBeNull()
  expect(after['a/b#1']?.list?.bots.find(bot => bot.bot === 'codex')?.active).toBe('on')
})

test('the pane opens on a failed check, and then on the tab the user chose', async ($, on) => {
  const runs: string[][] = []
  const ready = {
    ...QUIET,
    checks: [{ name: 'build', state: 'failure', url: 'https://run/1' }, { name: 'e2e', state: 'pending' }],
    passed: [{ name: 'docs', state: 'success', skipped: true }, { name: 'lint', state: 'success' }],
  }
  engine(on, runs, 0, { ready, report: { ...REPORT, open: [OPEN] } })
  await $.session.start({ cwd: '/', surface: 'desktop', isInteractive: true })
  await open($)

  const ui = await $.ui.mount({ ...PANE, surface: 'desktop' })
  expect((await ui.find({ type: 'Button', key: 'tab:checks' }))?.props).toMatchObject({ label: 'Checks  🔴 1  🟡 1  🟢 1', variant: 'primary' })
  expect((await ui.find({ type: 'Button', key: 'tab:findings' }))?.props).toMatchObject({ label: 'Findings  🔴 1  🟢 1  ⚪ 2', dimColor: true })
  expect((await ui.find({ type: 'Link', text: 'failed' }))?.props).toMatchObject({ href: 'https://run/1' })
  // A long name is cut before the link to the run.
  expect((await ui.find({ type: 'Box', key: 'check:col:1' }))?.props).toMatchObject({ flexShrink: 1, minWidth: 4, overflow: 'hidden' })
  expect((await ui.find({ type: 'Box', key: 'check:col:2' }))?.props).toMatchObject({ flexShrink: 0 })
  expect((await ui.find({ type: 'Text', text: /lint/ }))?.props).toMatchObject({ color: 'success' })
  expect((await ui.find({ type: 'Text', text: /skipped/ }))?.props).toMatchObject({ color: 'subtle' })
  expect(runs).toContainEqual(['rlp', '--json', 'report', 'owner/repo#7', '--max-age', '120'])
  // The choice stays, also for the next refresh.
  await ui.press({ key: 'tab:bots' })
  expect(await ui.find({ type: 'Button', key: 'codex' })).toBeDefined()
  await $.tool.call({ tool: 'Bash', command: 'rlp status owner/repo#7' })
  await settle()
  expect(await ui.find({ type: 'Button', key: 'codex' })).toBeDefined()
  await ui.unmount()
})

test('the pane opens on the findings while one is open', async ($, on) => {
  const runs: string[][] = []
  engine(on, runs, 0, { report: { ...REPORT, open: [OPEN] } })
  await $.session.start({ cwd: '/', surface: 'desktop', isInteractive: true })
  await open($)

  const ui = await $.ui.mount({ ...PANE, surface: 'desktop' })
  expect((await ui.find({ type: 'Link', text: /c\.rs/ }))?.props).toMatchObject({ href: 'https://x/5' })
  expect((await ui.find({ type: 'Text', text: /came back/ }))?.text).toBe('Checked in parse(). · came back 1×')
  expect(await ui.find({ type: 'Text', text: 'fixed' })).toBeDefined()
  expect(await ui.find({ type: 'Text', text: 'abcdef1' })).toBeDefined()
  expect((await ui.find({ type: 'Text', text: /unwrap/ }))?.text).toBe('rule unwrap')
  await ui.press({ key: 'tab:checks' })
  expect((await ui.find({ type: 'Text', text: /e2e|build/ }))?.text).toBe('build')
  expect(await ui.find({ type: 'Text', text: '⏳' })).toBeDefined()
  await ui.unmount()
})

test('the columns of the tables never wrap below each other', async ($, on) => {
  engine(on, [], 0, { report: { ...REPORT, open: [OPEN] } })
  await $.session.start({ cwd: '/', surface: 'vscode', isInteractive: true })
  await open($)

  const ui = await $.ui.mount({ ...PANE, surface: 'vscode' })
  const box = async (key: string) => (await ui.find({ type: 'Box', key }))?.props
  expect(await box('finding:table')).toMatchObject({ flexWrap: 'nowrap' })
  // The path gives way, and the note sooner, though a commit always fits.
  expect(await box('finding:col:2')).toMatchObject({ flexShrink: 0 })
  expect(await box('finding:col:3')).toMatchObject({ flexShrink: 1, minWidth: 4, overflow: 'hidden' })
  expect(await box('finding:col:4')).toMatchObject({ flexShrink: 3, minWidth: 7, overflow: 'hidden' })
  await ui.press({ key: 'tab:checks' })
  expect(await box('check:table')).toMatchObject({ flexWrap: 'nowrap' })
  await ui.press({ key: 'tab:bots' })
  expect(await box('table:codex')).toMatchObject({ flexWrap: 'nowrap' })
  await ui.unmount()
})

for (const [surface, height] of [['terminal', 1], ['vscode', 1.6]] as const) {
  test(`the buttons of the pane keep their height however long the list is (${surface})`, async ($, on) => {
    engine(on, [])
    await $.session.start({ cwd: '/', surface, isInteractive: true })
    await open($)

    const ui = await $.ui.mount({ ...PANE, surface })
    for (const tab of ['checks', 'findings', 'bots']) {
      expect((await ui.find({ type: 'Box', key: `cell:${tab}` }))?.props).toMatchObject({ height, flexShrink: 0 })
    }
    await ui.unmount()
  })
}

test('a tab says what it could not read', async ($, on) => {
  const runs: string[][] = []
  engine(on, runs, 0, {
    ready: { ...QUIET, checks: [] },
    report: { entries: [], open: [] },
    answer: argv => (argv[2] === 'ready' ? { exitCode: 2, stdout: '', stderr: 'rlp: no token\n' } : null),
  })
  await $.session.start({ cwd: '/', surface: 'desktop', isInteractive: true })
  await open($)

  const ui = await $.ui.mount({ ...PANE, surface: 'desktop' })
  await ui.press({ key: 'tab:checks' })
  expect((await ui.find({ type: 'Text', text: /token/ }))?.text).toBe('rlp: no token')
  await ui.press({ key: 'tab:findings' })
  expect((await ui.find({ type: 'Text', text: /findings/ }))?.text).toBe('no findings')
  await ui.unmount()
})

test('the tabs say when there is nothing, and the findings why rlp could not report them', async ($, on) => {
  const runs: string[][] = []
  engine(on, runs, 0, {
    ready: { ...QUIET, checks: [] },
    answer: argv => (argv[2] === 'report' ? { exitCode: 2, stdout: '', stderr: "error: unexpected argument '--max-age'\n" } : null),
  })
  await $.session.start({ cwd: '/', surface: 'desktop', isInteractive: true })
  await open($)

  const ui = await $.ui.mount({ ...PANE, surface: 'desktop' })
  await ui.press({ key: 'tab:checks' })
  expect((await ui.find({ type: 'Text', text: /checks/ }))?.text).toBe('no checks')
  await ui.press({ key: 'tab:findings' })
  expect((await ui.find({ type: 'Text', text: /max-age/ }))?.text).toBe("error: unexpected argument '--max-age'")
  await ui.unmount()
})

test('the findings say when a later read failed, above what was read before', async ($, on) => {
  const runs: string[][] = []
  let fail = false
  engine(on, runs, 0, {
    report: { ...REPORT, open: [OPEN] },
    answer: argv => (fail && argv[2] === 'report' ? { exitCode: 1, stdout: '', stderr: 'rlp: rate limited\n' } : null),
  })
  await $.session.start({ cwd: '/', surface: 'desktop', isInteractive: true })
  await open($)
  fail = true
  await $.tool.call({ tool: 'Bash', command: 'rlp status owner/repo#7' })
  await settle()

  const ui = await $.ui.mount({ ...PANE, surface: 'desktop' })
  expect((await ui.find({ type: 'Text', text: /rate/ }))?.props).toMatchObject({ color: 'error' })
  expect(await ui.find({ type: 'Link', text: /c\.rs/ })).toBeDefined()
  await ui.unmount()
})

test('a thread a person opened counts and shows in the findings, also when rlp could not report', async ($, on) => {
  const runs: string[][] = []
  engine(on, runs, 0, {
    ready: { ...QUIET, open_threads: [{ id: 9, author: 'alice', path: 'd.rs', line: 3, url: 'https://x/9' }] },
    answer: argv => (argv[2] === 'report' ? { exitCode: 1, stdout: '', stderr: 'rlp: rate limited\n' } : null),
  })
  await $.session.start({ cwd: '/', surface: 'desktop', isInteractive: true })
  await open($)

  const ui = await $.ui.mount({ ...PANE, surface: 'desktop' })
  expect((await ui.find({ type: 'Button', key: 'tab:findings' }))?.props).toMatchObject({ label: 'Findings  🔴 1' })
  expect((await ui.find({ type: 'Text', text: /rate/ }))?.props).toMatchObject({ color: 'error' })
  expect((await ui.find({ type: 'Link', text: 'd.rs:3' }))?.props).toMatchObject({ href: 'https://x/9' })
  expect(await ui.find({ type: 'Text', text: 'no findings' })).toBeUndefined()
  await ui.unmount()
})

// The versions of the plugin and of rlp, in red when they differ; a build
// of rlp compares by its x.y.z.
for (const [version, text, color] of [
  [`rlp ${VERSION}\n`, `plugin ${VERSION} · rlp ${VERSION}`, 'subtle'],
  [`rlp ${VERSION}-dev\n`, `plugin ${VERSION} · rlp ${VERSION}-dev`, 'subtle'],
  ['rlp 9.9.9\n', `plugin ${VERSION} · rlp 9.9.9`, 'error'],
  [null, `plugin ${VERSION} · rlp ?`, 'error'],
] as const) {
  test(`the pane names the versions of the plugin and of rlp (${text})`, async ($, on) => {
    const runs: string[][] = []
    engine(on, runs, 0, {
      version: version ?? '',
      answer: argv => (version === null && argv[1] === '--version' ? { deny: 'rlp: not found' } : null),
    })
    await $.session.start({ cwd: '/', surface: 'desktop', isInteractive: true })
    await open($)

    const ui = await $.ui.mount({ ...PANE, surface: 'desktop' })
    expect((await ui.find({ type: 'Text', text: /^plugin / }))?.props).toMatchObject({ color })
    expect((await ui.find({ type: 'Text', text: /^plugin / }))?.text).toBe(text)
    await ui.unmount()
  })
}

const OPEN_SIGN = { text: '●', color: 'error' }
const OPEN_WORD = { text: 'open', color: 'error' }

test('the pull requests the session named are kept for a resume', async ($, on) => {
  const runs: string[][] = []
  // Each session keeps its own, and only those that named one last.
  const many = Object.fromEntries(Array.from({ length: 25 }, (_, i) => [`old${i}`, { prs: ['x/y#1'], at: -1 - i }]))
  const store = new Map<string, unknown>([['named', many]])
  engine(on, runs, 0, { store })
  await $.session.start({ cwd: '/', surface: 'terminal', isInteractive: true })
  await $.tool.call({ tool: 'Bash', command: 'rlp watch owner/repo#42' })
  await settle()
  const kept = store.get('named') as Record<string, unknown>
  expect(Object.keys(kept)).toHaveLength(20)
  expect(kept.s1).toMatchObject({ prs: ['owner/repo#42'] })
  // Naming it again keeps it as it is; a store that holds something else
  // starts afresh.
  const same = { s1: kept.s1 }
  store.set('named', same)
  await $.tool.call({ tool: 'Bash', command: 'rlp status owner/repo#42' })
  await settle()
  expect(store.get('named')).toBe(same)
  store.set('named', 'garbage')
  await $.tool.call({ tool: 'Bash', command: 'rlp status a/b#4' })
  await settle()
  expect(Object.keys(store.get('named') as object)).toEqual(['s1'])
})

test('the pull requests named before a resume come back', async ($, on) => {
  const runs: string[][] = []
  const store = new Map<string, unknown>([['named', { s1: { prs: ['owner/repo#42', 'other/repo#5'], at: 1 } }]])
  engine(on, runs, 0, { store })
  await $.session.start({ cwd: '/', surface: 'terminal', isInteractive: true })
  await settle()
  const band = await $.ui.mount({ ...BAND, surface: 'terminal' })
  expect(await band.find({ type: 'Button', key: 'browse:owner/repo#42' })).toBeDefined()
  expect(await band.find({ type: 'Button', key: 'browse:other/repo#5' })).toBeDefined()
  await band.unmount()
})

test('the rows of the checks and findings tabs', () => {
  const ready = { ...QUIET, checks: [{ name: 'a', state: 'failure' }] } as never
  expect(checkRows(ready)).toEqual([
    { cells: [{ text: '✗', color: 'error' }, { text: 'a', color: 'error' }, { text: 'failed', color: 'error' }], url: null, linked: 2 },
  ])
  const rows = findingRows({
    entries: [
      { id: '1', kind: 'fixed', url: 'u1', path: 'a.rs', line: null },
      { id: '2', kind: 'rejected', url: 'u2', same_as: 'gone', bot: 'codex', path: 'b.rs', line: 2 },
    ],
    open: [{ id: '3', url: 'u3' }],
  })
  expect(rows.map(row => row.cells.map(cell => cell.text))).toEqual([
    ['●', 'open', '?', 'conversation'],
    ['✓', 'fixed', '?', 'a.rs', ''],
    ['–', 'rejected', 'codex', 'b.rs:2', ''],
  ])
  // A review thread rlp does not report, such as one a person opened, shows
  // as open too; one it reports shows once.
  const threads = [
    { id: 3, bot: 'codex', url: 'u3' },
    { id: 4, author: 'alice', path: 'c.rs', line: 7, url: 'u4' },
    { id: 5 },
  ]
  expect(findingRows({ entries: [], open: [{ id: '3', url: 'u3' }] }, threads)).toEqual([
    { cells: [OPEN_SIGN, OPEN_WORD, { text: '?' }, { text: 'conversation' }], url: 'u3', linked: 3 },
    { cells: [OPEN_SIGN, OPEN_WORD, { text: 'alice' }, { text: 'c.rs:7' }], url: 'u4', linked: 3 },
    { cells: [OPEN_SIGN, OPEN_WORD, { text: '?' }, { text: 'conversation' }], url: null, linked: 3 },
  ])
  expect(versions(null)).toEqual({ text: `plugin ${VERSION} · rlp …`, color: 'subtle' })
  expect(versions({ version: 'x' }).color).toBe('error')
})

test('finds the processes above a program', () => {
  expect(above('9\n  1 0\n  5 1\n  7 5\n  9 7\n 11 5\n')).toEqual([7, 5])
  expect(above('9\n9 8\n8 9\n')).toEqual([8, 9])
  expect(above('')).toEqual([])
})

const NOTE = '/home/me/.cache/review-loop/vscode/5'

// A session in a window of VS Code, whose process is 5.
function inWindow(on: any, more: object = {}) {
  const opened: string[] = []
  const files = new Map([[`${NOTE}.json`, '{}']])
  const answer = (argv: readonly string[]) => (argv[0] === 'sh' ? { exitCode: 0, stdout: '9\n5 1\n7 5\n9 7\n', stderr: '' } : null)
  const clock = engine(on, [], 0, { opened, files, answer, surfaces: ['vscode'], env: { HOME: '/home/me' }, ...more })

  return { opened, files, clock }
}

test('opens the extension of the window instead of the pane', async ($, on) => {
  const { opened, files, clock } = inWindow(on)
  await $.session.start({ cwd: '/', surface: 'vscode', isInteractive: true })
  await settle()
  const ran = $.command.run({ command: 'rlp', args: '' } as never)
  await settle()
  await clock.advance(60)
  await ran
  expect(files.get(`taken:${NOTE}.open`)).toBe('{"pr":null}')
  const band = await $.ui.mount({ ...BAND, surface: 'vscode' })
  const pressed = band.press({ key: 'open:owner/repo#7' })
  await settle()
  await clock.advance(60)
  await pressed
  expect(files.get(`taken:${NOTE}.open`)).toBe('{"pr":"owner/repo#7"}')
  expect(opened).toEqual([])
  await band.unmount()
})

test('opens the pane where the extension takes no request', async ($, on) => {
  const { opened, files, clock } = inWindow(on, { taken: false })
  await $.session.start({ cwd: '/', surface: 'vscode', isInteractive: true })
  const ran = $.command.run({ command: 'rlp', args: '' } as never)
  for (let i = 0; i < 25; i++) {
    await settle()
    await clock.advance(60)
  }
  await ran
  expect(opened).toEqual(['rlp'])
  expect([...files.keys()]).toEqual([`${NOTE}.json`])
})

for (const [why, more] of [
  ['in a terminal', { surfaces: ['terminal'] }],
  ['without the extension in the window', { files: new Map() }],
  ['without a home directory', { env: {} }],
] as const) {
  test(`opens the pane ${why}`, async ($, on) => {
    const { opened } = inWindow(on, more)
    await $.session.start({ cwd: '/', surface: 'vscode', isInteractive: true })
    await open($)
    expect(opened).toEqual(['rlp'])
  })
}

// A session in a terminal of cmux, where `rlp open` ends with `exitCode`.
function inCmux(on: any, exitCode: number, more: object = {}) {
  const opened: string[] = []
  const runs: string[][] = []
  const answer = (argv: readonly string[]) => (argv[1] === 'open' ? { exitCode, stdout: '', stderr: '' } : null)
  engine(on, runs, 0, { opened, answer, surfaces: ['terminal'], env: { HOME: '/home/me', CMUX_WORKSPACE_ID: 'w' }, ...more })

  return { opened, calls: () => runs.filter(argv => argv[1] === 'open') }
}

test('opens the overview of cmux instead of the pane', async ($, on) => {
  const { opened, calls } = inCmux(on, 0)
  await $.session.start({ cwd: '/', surface: 'terminal', isInteractive: true })
  await settle()
  await $.command.run({ command: 'rlp', args: '' } as never)
  const band = await $.ui.mount({ ...BAND, surface: 'terminal' })
  await band.press({ key: 'open:owner/repo#7' })
  expect(calls()).toEqual([['rlp', 'open'], ['rlp', 'open', 'owner/repo#7']])
  expect(opened).toEqual([])
  await band.unmount()
})

for (const [why, exitCode, more, asked] of [
  ["where cmux can't show it", 2, {}, 1],
  ['in another terminal', 0, { env: { HOME: '/home/me' } }, 0],
] as const) {
  test(`opens the pane ${why}`, async ($, on) => {
    const { opened, calls } = inCmux(on, exitCode, more)
    await $.session.start({ cwd: '/', surface: 'terminal', isInteractive: true })
    await open($)
    expect(opened).toEqual(['rlp'])
    expect(calls().length).toBe(asked)
  })
}

test('opens the pane in cmux where the user wants it', { options: { pane: 'claude' } }, async ($, on) => {
  const { opened, calls } = inCmux(on, 0)
  await $.session.start({ cwd: '/', surface: 'terminal', isInteractive: true })
  await open($)
  expect(opened).toEqual(['rlp'])
  expect(calls()).toEqual([])
})

test('opens the pane where the user wants it', { options: { pane: 'claude' } }, async ($, on) => {
  const { opened } = inWindow(on)
  await $.session.start({ cwd: '/', surface: 'vscode', isInteractive: true })
  await open($)
  expect(opened).toEqual(['rlp'])
})
