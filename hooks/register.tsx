import { atom, read, update } from 'claude-code'
import type { EngineInterface, Register } from 'claude-code'

import type { Bot, BotList, View } from '../types'

import { commandPr, prOf } from './pr'
import { checkoutPr, failure, readBots, readPr, rlp } from './read'
import { drawBand, drawPane } from './draw'
import { merged, shown } from './view'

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
    plain: { list: null, ready: null, error: null },
    selected: null,
    failed: null,
  } as View,
  { shape: 'view-4' },
)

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
    return drawBand($.ui.resolve(e), v, pr => openPane($, pr))
  })

  on('ui.render', { component: 'Pane', requestId: PANE }, async ($, e) => {
    return drawPane($.ui.resolve(e), await read($, view), {
      select: pr => update($, view, old => ({ ...old, selected: pr })),
      toggle: (bot, list) => toggle($, bot, list),
      reset: () => reset($),
    })
  })
}
