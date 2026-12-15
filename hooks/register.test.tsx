import { expect, test } from 'claude-code/testing'

const PANE = {
  plugin: 'review-loop',
  component: 'Pane',
  requestId: 'review-bots',
  props: {
    title: 'Review bots',
    isFocused: false,
    bodyColumns: 80,
    placement: 'dock',
    scroll: { offset: 0, bodyRows: 20 },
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
    { bot: 'sourcery', active: 'off', can_request: true },
  ],
}

type Run = { argv: readonly string[] }

// Stands for the engine under the plugin: rlp answers with LIST, gh with the
// pull request of the checkout, and every program run is kept in `runs`.
function engine(on: any, runs: string[][], gh = 0) {
  on('command.register', () => ({ value: { command: 'review-bots' } }))
  on('ui.open', () => ({ value: { isPlaced: true } }))
  on('ui.toast', () => ({ value: undefined }))
  on('clock.every', () => ({ value: { cancel: () => {} } }))
  on('session.start', (_: unknown, e: { cwd: string }) => ({ cwd: e.cwd }))
  on('tool.call', () => ({ result: {} }))
  on('process.run', (_: unknown, e: Run) => {
    runs.push([...e.argv])
    if (e.argv[0] === 'gh') {
      return {
        value: {
          exitCode: gh,
          stdout: 'https://github.com/owner/repo/pull/7\n',
          stderr: '',
        },
      }
    }

    return { value: { exitCode: 0, stdout: JSON.stringify(LIST), stderr: '' } }
  })
}

for (const surface of ['terminal', 'desktop'] as const) {
  test(`the pane lists the bots of the pull request (${surface})`, async ($, on) => {
    const runs: string[][] = []
    engine(on, runs)
    await $.session.start({ cwd: '/', surface, isInteractive: true })
    await $.tool.call({ tool: 'Bash', command: 'rlp watch owner/repo#42 --request' })

    const ui = await $.ui.mount({ ...PANE, surface })
    expect((await ui.find({ type: 'Text', text: /owner\/repo#42/ }))?.text).toBe(
      'owner/repo#42',
    )
    expect((await ui.find({ type: 'Text', text: /checkout/ }))?.text).toBe(
      'chosen for this checkout',
    )
    expect(runs).toContainEqual(['rlp', '--json', 'bots', 'owner/repo#42'])
    expect((await ui.find({ type: 'Button', key: 'codex' }))?.text).toBe(
      '● codex  reviewing  passed 3/4  1 pending  findings 3 (1 open)',
    )
    expect((await ui.find({ type: 'Button', key: 'sourcery' }))?.text).toBe('○ sourcery')
    await ui.unmount()
  })
}

test('a press switches the bot', async ($, on) => {
  const runs: string[][] = []
  engine(on, runs)
  await $.session.start({ cwd: '/', surface: 'desktop', isInteractive: true })

  const ui = await $.ui.mount({ ...PANE, surface: 'desktop' })
  await ui.press({ key: 'codex' })
  await ui.press({ key: 'sourcery' })
  await ui.press({ key: 'reset' })
  expect(runs).toContainEqual(['rlp', 'bots', 'off', 'codex'])
  expect(runs).toContainEqual(['rlp', 'bots', 'on', 'sourcery'])
  expect(runs).toContainEqual(['rlp', 'bots', 'reset', '--local'])
  await ui.unmount()
})

test('without a call of rlp, the pull request of the checkout counts', async ($, on) => {
  const runs: string[][] = []
  engine(on, runs)
  await $.session.start({ cwd: '/', surface: 'desktop', isInteractive: true })

  const ui = await $.ui.mount({ ...PANE, surface: 'desktop' })
  expect((await ui.find({ type: 'Text', text: /owner\/repo#7/ }))?.text).toBe('owner/repo#7')
  await ui.unmount()
})

test('without a pull request, the pane still lists the bots', async ($, on) => {
  const runs: string[][] = []
  engine(on, runs, 1)
  await $.session.start({ cwd: '/', surface: 'desktop', isInteractive: true })

  const ui = await $.ui.mount({ ...PANE, surface: 'desktop' })
  expect((await ui.find({ type: 'Text', text: /No pull request/ }))?.text).toBe(
    'No pull request yet',
  )
  expect(runs).toContainEqual(['rlp', '--json', 'bots'])
  await ui.unmount()
})

test('an error of rlp is shown', async ($, on) => {
  on('command.register', () => ({ value: { command: 'review-bots' } }))
  on('ui.open', () => ({ value: { isPlaced: true } }))
  on('clock.every', () => ({ value: { cancel: () => {} } }))
  on('session.start', (_, e) => ({ cwd: e.cwd }))
  on('process.run', () => ({
    value: { exitCode: 2, stdout: '', stderr: 'rlp: no GitHub token\n' },
  }))
  await $.session.start({ cwd: '/', surface: 'desktop', isInteractive: true })

  const ui = await $.ui.mount({ ...PANE, surface: 'desktop' })
  expect((await ui.find({ type: 'Text', text: /token/ }))?.text).toBe('rlp: no GitHub token')
  await ui.unmount()
})
