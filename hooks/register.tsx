import { atom, read, update } from 'claude-code'
import type { EngineInterface, Register } from 'claude-code'

import type { Bot, BotList, View } from '../types'

const PANE = 'review-bots'
const TITLE = 'Review bots'
const COMMAND = 'review-bots'
const EVERY_MS = 60_000

const view = atom(
  { plugin: 'review-loop', key: 'view' } as const,
  { pr: null, named: null, list: null, error: null, failed: null } as View,
  { shape: 'view-2' },
)

// A pull request as rlp takes it: its URL, owner/repo#123 or
// github:owner/repo#123. Each is turned into owner/repo#123.
const PR =
  /https:\/\/github\.com\/([\w.-]+\/[\w.-]+)\/pull\/(\d+)|(?:github:)?([\w.-]+\/[\w.-]+)#(\d+)/

export function prOf(text: string): string | null {
  const found = text.match(PR)
  if (!found) return null

  return found[1] ? `${found[1]}#${found[2]}` : `${found[3]}#${found[4]}`
}

// A call of rlp in a shell command: as a word at the start or after a pipe,
// `&&`, `;` or a path.
const RLP = /(?:^|[\s;&|(/])rlp\s/g

// A quoted argument that is just a pull request.
const QUOTED_PR = new RegExp(`^(?:${PR.source})$`)

// The pull request the last call of rlp in a shell command names, leaving
// out quoted text such as a reason unless it is just a pull request: null if
// it names none, undefined if it runs no rlp.
export function commandPr(command: string): string | null | undefined {
  // Quoted text is an argument, never a command: drop it before looking for
  // calls, but keep a quoted pull request.
  const bare = command.replace(
    /"((?:[^"\\]|\\.)*)"|'([^']*)'/g,
    (_, double?: string, single?: string) => {
      const inner = double ?? single ?? ''

      return QUOTED_PR.test(inner) ? inner : ''
    },
  )
  const calls = [...bare.matchAll(RLP)]
  const last = calls.at(-1)
  if (last === undefined) return undefined
  const call = bare.slice(last.index + last[0].indexOf('rlp')).split(/&&|\|\||[;|\n]/)[0]

  return prOf(call)
}

async function rlp($: EngineInterface, argv: string[]) {
  return $.process.run(['rlp', ...argv], { timeoutMs: 60_000 })
}

function failure(stderr: string, fallback: string): string {
  const line = stderr.trim().split('\n').pop()

  return line ? line : fallback
}

// Each refresh has a number; only the latest one saves what it read, so a
// slow one can't bring back an older pull request.
let latest = 0

async function refresh($: EngineInterface): Promise<void> {
  const mine = ++latest
  const { named } = await read($, view)
  let pr = named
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
  if (mine !== latest) return
  if (ran.exitCode === 0) {
    const list = JSON.parse(ran.stdout) as BotList
    await update($, view, old => ({ ...old, pr, list, error: null }))
  } else {
    const error = failure(ran.stderr, `rlp exited with ${ran.exitCode}`)
    // The bots of another pull request are no longer the ones shown.
    await update($, view, old => ({
      ...old,
      list: old.pr === pr ? old.list : null,
      pr,
      error,
    }))
  }
}

// Runs a switch; its failure stays shown until a switch succeeds.
async function write($: EngineInterface, argv: string[], done: string): Promise<void> {
  let failed: string | null
  try {
    const ran = await rlp($, ['bots', ...argv])
    failed = ran.exitCode === 0 ? null : failure(ran.stderr, `rlp exited with ${ran.exitCode}`)
  } catch (error) {
    // rlp did not start or ran out of time.
    failed = error instanceof Error ? error.message : String(error)
  }
  if (failed === null) $.ui.toast(done)
  await update($, view, old => ({ ...old, failed }))
  await refresh($)
}

// The choice of this checkout only counts for its own repository, so a bot
// of another pull request is switched in the user configuration.
async function toggle($: EngineInterface, bot: Bot, list: BotList): Promise<void> {
  const verb = bot.active === 'on' ? 'off' : 'on'
  const scope = list.source === 'local' ? '--local' : '--global'
  await write($, [verb, scope, bot.bot], `${bot.bot} ${verb}`)
}

async function reset($: EngineInterface): Promise<void> {
  await write($, ['reset', '--local'], 'local bot choice removed')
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
  // The pull request is taken before the call runs, so a long one such as
  // rlp watch shows it while it runs.
  on('tool.call', async ($, e, next) => {
    let named: string | null | undefined
    if (e.tool === 'Bash') {
      named = commandPr(e.command)
    } else if (e.tool.startsWith('mcp__') && /rlp_/.test(e.tool)) {
      const pr = (e as { pr?: unknown }).pr
      named = typeof pr === 'string' ? prOf(pr) : null
    }
    if (named !== undefined && named !== null) {
      await update($, view, old => ({ ...old, named }))
      void refresh($)
    }
    const ran = await next(e)
    if (named !== undefined) await refresh($)

    return ran
  })

  on('ui.render', { component: 'Pane', requestId: PANE }, async ($, e) => {
    const { Box, Text, Button } = $.ui.resolve(e)
    const { pr, list, error, failed } = await read($, view)

    return (
      <Box flexDirection="column">
        <Text bold>{pr ?? 'No pull request yet'}</Text>
        {list !== null && <Text dimColor>{SOURCE[list.source]}</Text>}
        {list?.bots.map(bot => (
          <Button
            key={bot.bot}
            label={row(bot)}
            dimColor={bot.active === 'off'}
            onPress={() => toggle($, bot, list)}
          />
        ))}
        {list?.source === 'local' && (
          <Button key="reset" label="Forget the local choice" onPress={() => reset($)} />
        )}
        {list?.warning !== undefined && <Text dimColor>{list.warning}</Text>}
        {failed !== null && <Text dimColor>{failed}</Text>}
        {error !== null && <Text dimColor>{error}</Text>}
      </Box>
    )
  })
}
