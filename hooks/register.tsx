import { atom, read, update } from 'claude-code'
import type { EngineInterface, Register } from 'claude-code'

import type { Bot, BotList, Entry, View } from '../types'

import { commandPr, line, merged, paneShows, prOf, row, shown, SOURCE } from './text'
import type { Read } from './text'

const PANE = 'review-bots'
const TITLE = 'Review bots'
const COMMAND = 'review-bots'
const EVERY_MS = 60_000

const view = atom(
  { plugin: 'review-loop', key: 'view' } as const,
  {
    named: [],
    checkout: null,
    entries: {},
    plain: { list: null, error: null },
    selected: null,
    failed: null,
  } as View,
  { shape: 'view-3' },
)

async function rlp($: EngineInterface, argv: string[]) {
  return $.process.run(['rlp', ...argv], { timeoutMs: 60_000 })
}

function failure(stderr: string, fallback: string): string {
  const line = stderr.trim().split('\n').pop()

  return line ? line : fallback
}

// The pull request of the checkout, as gh finds it for its branch.
async function checkoutPr($: EngineInterface): Promise<string | null> {
  const found = await $.process
    .run(['gh', 'pr', 'view', '--json', 'url', '--jq', '.url'])
    .catch(() => null)

  return found && found.exitCode === 0 ? prOf(found.stdout) : null
}

// Whether gh says the pull request was merged or closed. When gh can't tell,
// it counts as open.
async function isClosed($: EngineInterface, pr: string): Promise<boolean> {
  const cut = pr.lastIndexOf('#')
  const found = await $.process
    .run(['gh', 'pr', 'view', pr.slice(cut + 1), '--repo', pr.slice(0, cut), '--json', 'state', '--jq', '.state'])
    .catch(() => null)

  return found !== null && found.exitCode === 0 && found.stdout.trim() !== 'OPEN'
}

// The bots rlp lists, for a pull request or none.
async function readBots($: EngineInterface, pr: string | null): Promise<Entry> {
  const argv = pr === null ? ['--json', 'bots'] : ['--json', 'bots', pr]
  const ran = await rlp($, argv).catch((error: unknown) => ({
    exitCode: 127,
    stdout: '',
    stderr: String(error),
  }))
  if (ran.exitCode === 0) return { list: JSON.parse(ran.stdout) as BotList, error: null }

  return { list: null, error: failure(ran.stderr, `rlp exited with ${ran.exitCode}`) }
}

// Each refresh has a number; only the latest one saves what it read, so a
// slow one can't bring back an older state.
let latest = 0

async function refresh($: EngineInterface): Promise<void> {
  const mine = ++latest
  const { named } = await read($, view)
  const checkout = named.length === 0 ? await checkoutPr($) : null
  const prs = named.length > 0 ? named : checkout === null ? [] : [checkout]
  const results = await Promise.all(prs.map(async pr => readPr($, pr)))
  // Without an open pull request, the pane still lists the bots.
  const plain = results.every(r => r.closed) ? await readBots($, null) : null
  if (mine !== latest) return
  await update($, view, old => merged(old, results, checkout, plain))
}

async function readPr($: EngineInterface, pr: string): Promise<Read> {
  const [closed, entry] = await Promise.all([isClosed($, pr), readBots($, pr)])

  return { pr, closed, entry }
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

async function openPane($: EngineInterface, pr: string | null): Promise<void> {
  if (pr !== null) await update($, view, old => ({ ...old, selected: pr }))
  await $.ui.open({ id: PANE, title: TITLE })
}

export const register: Register = on => {
  on('session.start', async ($, e, next) => {
    await $.command.register({
      name: COMMAND,
      description: 'Show the review bots of rlp and switch them on or off',
    })
    $.clock.every(EVERY_MS, () => refresh($))
    void refresh($)

    return next(e)
  })

  on('command.run', { command: COMMAND }, async $ => {
    await openPane($, null)
    await refresh($)

    return { text: 'Review bots pane opened.' }
  })

  // A call of rlp names a pull request the session works on, and may have
  // changed what it shows. The pull request is taken before the call runs,
  // so a long one such as rlp watch shows it while it runs.
  on('tool.call', async ($, e, next) => {
    let named: string | null | undefined
    if (e.tool === 'Bash') {
      named = commandPr(e.command)
    } else if (e.tool.startsWith('mcp__') && /rlp_/.test(e.tool)) {
      const pr = (e as { pr?: unknown }).pr
      named = typeof pr === 'string' ? prOf(pr) : null
    }
    if (named !== undefined && named !== null) {
      const pr = named
      await update($, view, old => ({
        ...old,
        named: old.named.includes(pr) ? old.named : [...old.named, pr],
        selected: pr,
      }))
      void refresh($)
    }
    const ran = await next(e)
    if (named !== undefined) await refresh($)

    return ran
  })

  // A line per pull request above the prompt, each with a button that opens
  // the pane on it.
  on('ui.render', { component: 'AbovePrompt' }, async ($, e, next) => {
    if (e.props.hasSurvey) return next(e)
    const v = await read($, view)
    const prs = shown(v)
    if (prs.length === 0) return next(e)
    const { Box, Text, Button } = $.ui.resolve(e)

    return (
      <Box flexDirection="column">
        {prs.map(pr => (
          <Box key={pr} flexDirection="row" gap={1}>
            <Text wrap="truncate-end">{line(pr, v.entries[pr])}</Text>
            <Button key={`open:${pr}`} plain label="[bots]" onPress={() => openPane($, pr)} />
          </Box>
        ))}
      </Box>
    )
  })

  on('ui.render', { component: 'Pane', requestId: PANE }, async ($, e) => {
    const { Box, Text, Button } = $.ui.resolve(e)
    const v = await read($, view)
    const prs = shown(v)
    const pr = paneShows(v)
    const { list, error } = pr === null ? v.plain : (v.entries[pr] ?? { list: null, error: null })

    return (
      <Box flexDirection="column">
        {prs.length > 1 && (
          <Box flexDirection="row" gap={1}>
            {prs.map(other => (
              <Button
                key={`pr:${other}`}
                label={other}
                dimColor={other !== pr}
                onPress={() => update($, view, old => ({ ...old, selected: other }))}
              />
            ))}
          </Box>
        )}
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
        {v.failed !== null && <Text dimColor>{v.failed}</Text>}
        {error !== null && <Text dimColor>{error}</Text>}
      </Box>
    )
  })
}
