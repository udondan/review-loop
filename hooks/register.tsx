import { atom, read, update } from 'claude-code'
import type { EngineInterface, Register } from 'claude-code'

import type { Bot, BotList, View } from '../types'

const PANE = 'review-bots'
const TITLE = 'Review bots'
const COMMAND = 'review-bots'
const EVERY_MS = 60_000

const view = atom(
  { plugin: 'review-loop', key: 'view' } as const,
  { pr: null, list: null, error: null } as View,
  { shape: 'view-1' },
)

// A pull request as rlp takes it: owner/repo#123, github:owner/repo#123 or
// its URL. Each is turned into owner/repo#123.
const REF = /(?:github:)?([\w.-]+\/[\w.-]+)#(\d+)/
const URL = /https:\/\/github\.com\/([\w.-]+\/[\w.-]+)\/pull\/(\d+)/

export function prOf(text: string): string | null {
  const found = text.match(URL) ?? text.match(REF)

  return found ? `${found[1]}#${found[2]}` : null
}

// Whether a shell command runs rlp: as a word at the start or after a pipe,
// `&&`, `;` or a path.
const RLP = /(?:^|[\s;&|(/])rlp\s/

async function rlp($: EngineInterface, argv: string[]) {
  return $.process.run(['rlp', ...argv], { timeoutMs: 60_000 })
}

function failure(stderr: string, fallback: string): string {
  const line = stderr.trim().split('\n').pop()

  return line ? line : fallback
}

async function refresh($: EngineInterface): Promise<void> {
  let { pr } = await read($, view)
  if (pr === null) {
    const found = await $.process
      .run(['gh', 'pr', 'view', '--json', 'url', '--jq', '.url'])
      .catch(() => null)
    pr = found && found.exitCode === 0 ? prOf(found.stdout) : null
  }

  const argv = pr === null ? ['--json', 'bots'] : ['--json', 'bots', pr]
  const ran = await rlp($, argv).catch((error: unknown) => ({
    exitCode: 127,
    stdout: '',
    stderr: String(error),
  }))
  if (ran.exitCode === 0) {
    const list = JSON.parse(ran.stdout) as BotList
    await update($, view, () => ({ pr, list, error: null }))
  } else {
    const error = failure(ran.stderr, `rlp exited with ${ran.exitCode}`)
    await update($, view, old => ({ pr, list: old.list, error }))
  }
}

async function toggle($: EngineInterface, bot: Bot): Promise<void> {
  const verb = bot.active === 'on' ? 'off' : 'on'
  const ran = await rlp($, ['bots', verb, bot.bot])
  if (ran.exitCode === 0) {
    $.ui.toast(`${bot.bot} ${verb}`)
  } else {
    const error = failure(ran.stderr, `rlp exited with ${ran.exitCode}`)
    await update($, view, old => ({ ...old, error }))
  }
  await refresh($)
}

async function reset($: EngineInterface): Promise<void> {
  const ran = await rlp($, ['bots', 'reset', '--local'])
  if (ran.exitCode === 0) $.ui.toast('local bot choice removed')
  await refresh($)
}

// One line per bot: whether it is on, its state, how many of its reviews
// passed, how many are pending and how many findings it raised.
export function row(bot: Bot): string {
  const mark = bot.active === 'on' ? '●' : bot.active === 'off' ? '○' : '◌'
  const parts = [`${mark} ${bot.bot}`]
  const review = bot.review
  if (review !== undefined) {
    const { rounds, findings } = review
    const passed = rounds.clean + rounds.findings
    const done = passed + rounds.quota + rounds.error + rounds.declined
    parts.push(review.state, `passed ${passed}/${done}`)
    if (rounds.pending > 0) parts.push(`${rounds.pending} pending`)
    parts.push(`findings ${findings.total} (${findings.open} open)`)
  }

  return parts.join('  ')
}

const SOURCE: Record<BotList['source'], string> = {
  local: 'chosen for this checkout',
  user: 'chosen in your configuration',
  repo: 'chosen by the repository',
  default: 'none chosen: a bot counts if it takes part',
}

export const register: Register = on => {
  on('session.start', async ($, e, next) => {
    await $.command.register({
      name: COMMAND,
      description: 'Show the review bots of rlp and switch them on or off',
    })
    void $.ui.open({ id: PANE, title: TITLE })
    $.clock.every(EVERY_MS, () => refresh($))
    void refresh($)

    return next(e)
  })

  on('command.run', { command: COMMAND }, async $ => {
    await $.ui.open({ id: PANE, title: TITLE })
    await refresh($)

    return { text: 'Review bots pane opened.' }
  })

  // A call of rlp names the pull request the session works on, and may have
  // changed what the pane shows.
  on('tool.call', async ($, e, next) => {
    const ran = await next(e)
    let text: string | null = null
    if (e.tool === 'Bash' && RLP.test(e.command)) {
      text = e.command
    } else if (e.tool.startsWith('mcp__') && /rlp_/.test(e.tool)) {
      const pr = (e as { pr?: unknown }).pr
      text = typeof pr === 'string' ? pr : null
    }
    if (text !== null) {
      const pr = prOf(text)
      if (pr !== null) await update($, view, old => ({ ...old, pr }))
      await refresh($)
    }

    return ran
  })

  on('ui.render', { component: 'Pane', requestId: PANE }, async ($, e) => {
    const { Box, Text, Button } = $.ui.resolve(e)
    const { pr, list, error } = await read($, view)

    return (
      <Box flexDirection="column">
        <Text bold>{pr ?? 'No pull request yet'}</Text>
        {list !== null && <Text dimColor>{SOURCE[list.source]}</Text>}
        {list?.bots.map(bot => (
          <Button
            key={bot.bot}
            label={row(bot)}
            dimColor={bot.active === 'off'}
            onPress={() => toggle($, bot)}
          />
        ))}
        {list?.source === 'local' && (
          <Button key="reset" label="Forget the local choice" onPress={() => reset($)} />
        )}
        {list?.warning !== undefined && <Text dimColor>{list.warning}</Text>}
        {error !== null && <Text dimColor>{error}</Text>}
      </Box>
    )
  })
}
