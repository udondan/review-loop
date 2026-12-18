import { atom, read, update } from 'claude-code'
import type { EngineInterface, Register } from 'claude-code'

import type { Bot, BotList, View } from '../types'

import { KEPT, kept, restored, union } from './kept'
import { toolPr } from './pr'
import { MAX_AGE_S, checkoutPr, checkoutRepos, failure, readBots, readPr, readVersion, rlp, switchScope } from './read'
import { drawBand, drawPane } from './draw'
import { stamped } from './stamp'
import { switchArgs } from './switch'
import { EMPTY, flipped, merged, paneShows, shown } from './view'

const PANE = 'review-bots'
const TITLE = 'Review loop'
const COMMAND = 'review-bots'
// How often the band looks whether rlp changed what it keeps of a pull
// request: a look at a file's time, which asks neither rlp nor GitHub.
const TICK_MS = 1_500
// How long the band shows what it read when nothing changed: a little over
// MAX_AGE_S, so the parts it read last are old enough to be read anew.
const STALE_MS = (MAX_AGE_S + 10) * 1_000

const view = atom(
  { plugin: 'review-loop', key: 'view' } as const,
  {
    named: [],
    checkout: null,
    repos: [],
    entries: {},
    plain: EMPTY,
    selected: null,
    failed: null,
    busy: null,
    offOpen: false,
    tab: null,
    cli: null,
  } as View,
  { shape: 'view-9' },
)

// Keeps the named pull requests of the session for a resume, when they
// changed.
async function keep($: EngineInterface): Promise<void> {
  const { named } = await read($, view)
  const next = kept(await $.store.get(KEPT), await $.session.id(), named, await $.clock.now())
  if (next !== null) await $.store.set(KEPT, next)
}

// Each refresh has a number. One saves what it read unless a later one
// already did, so a slow one can't bring back an older state, and a new one
// never throws away what an earlier one finished.
let started = 0
let saved = 0
// When the last refresh started, by the session's clock.
let looked = Number.NEGATIVE_INFINITY
let ticking = false

// rlp takes what any rlp command, a running watch above all, read of a pull
// request lately, so a refresh asks GitHub only for what nobody read then.
// The bots and findings of a pull request, which take more calls to GitHub,
// are read only for an open pane.
async function refresh($: EngineInterface): Promise<void> {
  const mine = ++started
  looked = await $.clock.now()
  const v = await read($, view)
  const checkout = v.named.length === 0 ? await checkoutPr($) : null
  const prs = shown({ ...v, checkout })
  const open = (await $.ui.panes()).some(p => p.id === PANE && p.isShown)
  // The open pane shows at once which bot is on, from the configuration,
  // which rlp reads without GitHub; how they reviewed follows.
  if (open) {
    const fast = await readBots($, null)
    if (fast.list !== null) await update($, view, old => ({ ...old, plain: { ...old.plain, list: fast.list } }))
  }
  const pane = open ? paneShows({ ...v, checkout }) : null
  const results = await Promise.all(prs.map(async pr => readPr($, pr, { pane: pr === pane })))
  // The bots of the configuration alone, which rlp reads without GitHub: the
  // open pane shows from them which bot is on, and without an open pull
  // request it still lists them.
  const plain = open || results.every(r => r.closed) ? await readBots($, null) : null
  const repos = (await checkoutRepos($)) ?? v.repos
  // The open pane tells the version of rlp; once read, it stays, unless rlp
  // did not run.
  const cli = open && v.cli?.version == null ? { version: await readVersion($) } : null
  if (mine < saved) return
  saved = mine
  await update($, view, old => ({ ...merged(old, results, checkout, plain), repos, cli: cli ?? old.cli }))
  await keep($)
}

// Runs a switch; its failure stays shown until a switch succeeds.
async function write($: EngineInterface, argv: string[], done: string, flip?: { pr: string | null; bot: string; verb: 'on' | 'off' }): Promise<void> {
  let failed: string | null
  try {
    const ran = await rlp($, ['bots', ...argv])
    failed = ran.exitCode === 0 ? null : failure(ran.stderr, `rlp exited with ${ran.exitCode}`)
  } catch (error) {
    // rlp did not start or ran out of time.
    failed = error instanceof Error ? error.message : String(error)
  }
  if (failed === null) $.ui.toast(done)
  // Which bots are on shows at once; how they reviewed follows.
  const plain = await readBots($, null)
  // The pull request it was switched for takes the switch at once too, so no
  // press acts on a state read before it, even while GitHub is not read again.
  const switched = failed === null && flip !== undefined ? flip : null
  await update($, view, old => ({
    ...old,
    failed,
    busy: null,
    plain: { ...old.plain, list: plain.list ?? old.plain.list },
    entries: switched === null ? old.entries : flipped(old.entries, switched),
  }))
  // A press has a few seconds; reading GitHub again may take longer.
  void refresh($)
}

// While the pane shows a pull request, a bot is switched for it alone, with
// its labels, so the gate waits for the same bots. Without one, a bot is
// switched for this checkout, starting from the bots active without it.
async function toggle($: EngineInterface, bot: Bot, list: BotList): Promise<void> {
  const v = await read($, view)
  // One switch at a time; the pressed bot says so until it is done.
  if (v.busy !== null) return
  await update($, view, old => ({ ...old, busy: bot.bot }))
  // A bot on by itself (auto) is active too: a press turns it off.
  const verb = bot.active === 'off' ? 'on' : 'off'
  const pr = paneShows(v)
  if (pr !== null) {
    await write($, [verb, bot.bot, '--pr', pr], `${bot.bot} ${verb} for ${pr}`, { pr, bot: bot.bot, verb })
    return
  }
  const scope = await switchScope($, list.source)
  if (scope === null) {
    const failed = "can't tell the repositories of the checkout: git remote failed"
    await update($, view, old => ({ ...old, failed, busy: null }))
    return
  }
  await write($, switchArgs(bot, list, verb, scope), `${bot.bot} ${verb}`, { pr: null, bot: bot.bot, verb })
}

async function reset($: EngineInterface): Promise<void> {
  await write($, ['reset', '--local'], 'local bot choice removed')
}

async function openPane($: EngineInterface, pr: string | null): Promise<void> {
  if (pr !== null) await update($, view, old => ({ ...old, selected: pr }))
  await $.ui.open({ id: PANE, title: TITLE })
  void refresh($)
}

// The band's button: opens the pane on `pr`, switches an open pane to it,
// and closes the pane when it shows `pr` already.
async function togglePane($: EngineInterface, pr: string): Promise<void> {
  const up = (await $.ui.panes()).some(p => p.id === PANE && p.isShown)
  if (up && (await read($, view)).selected === pr) return $.ui.close({ id: PANE })
  await openPane($, pr)
}

async function select($: EngineInterface, pr: string): Promise<void> {
  await update($, view, old => ({ ...old, selected: pr }))
  void refresh($)
}

// Asks GitHub only while a surface draws the session: a terminal, VS Code,
// the desktop or mobile app. A run nobody looks at, such as claude -p, has
// none and asks nothing. The SDK, as VS Code uses it, starts a session that
// is not interactive and attaches its surface later, so this is asked each
// time and not once at the start.
async function look($: EngineInterface): Promise<void> {
  if ((await $.session.surfaces()).length > 0) await refresh($)
}

// Refreshes as soon as any rlp command, a watch above all, changed what it
// keeps of a shown pull request, and once what the band shows is older than
// STALE_MS, for the parts no command read since.
async function tick($: EngineInterface): Promise<void> {
  if (ticking) return
  ticking = true
  try {
    const changed = await stamped($, await read($, view))
    if (changed || (await $.clock.now()) - looked >= STALE_MS) await look($)
  } finally {
    ticking = false
  }
}

export const register: Register = on => {
  on('session.start', async ($, e, next) => {
    await $.command.register({
      name: COMMAND,
      description: 'Show the checks, findings and review bots of a pull request, and switch the bots on or off',
    })
    // The pull requests named before a resume come back.
    const named = restored(await $.store.get(KEPT), await $.session.id())
    await update($, view, old => ({ ...old, named: union(old.named, named) }))
    $.clock.every(TICK_MS, () => tick($))
    void look($)

    return next(e)
  })

  // A surface that joins later, such as VS Code, sees the state at once.
  on('session.attach', async ($, e, next) => {
    void look($)

    return next(e)
  })

  on('command.run', { command: COMMAND }, async $ => {
    await openPane($, null)

    return { text: 'Review loop pane opened.' }
  })

  // A call of rlp names a pull request the session works on, and may have
  // changed what it shows. The pull request is taken before the call runs,
  // so a long one such as rlp watch shows it while it runs.
  on('tool.call', async ($, e, next) => {
    const named = toolPr(e as { tool: string; command?: unknown; pr?: unknown })
    if (named !== undefined && named !== null) {
      const pr = named
      await update($, view, old => ({
        ...old,
        named: old.named.includes(pr) ? old.named : [...old.named, pr],
        selected: pr,
      }))
      await keep($)
      void look($)
    }
    const ran = await next(e)
    // The call's result does not wait for GitHub.
    if (named !== undefined) void look($)

    return ran
  })

  // A line per pull request above the prompt, each with a button that opens
  // the pane on it.
  on('ui.render', { component: 'AbovePrompt' }, async ($, e, next) => {
    if (e.props.hasSurvey) return next(e)
    const v = await read($, view)
    const prs = shown(v)
    if (prs.length === 0) return next(e)
    return drawBand($.ui.resolve(e), v, pr => togglePane($, pr), e.surface)
  })

  on('ui.render', { component: 'Pane', requestId: PANE }, async ($, e) => {
    return drawPane($.ui.resolve(e), await read($, view), {
      select: pr => select($, pr),
      toggle: (bot, list) => toggle($, bot, list),
      reset: () => reset($),
      fold: () => update($, view, old => ({ ...old, offOpen: !old.offOpen })),
      tab: tab => update($, view, old => ({ ...old, tab })),
    }, e.surface)
  })
}
