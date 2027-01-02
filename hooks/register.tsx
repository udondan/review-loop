import { atom, read, update } from 'claude-code'
import type { EngineInterface, Register } from 'claude-code'

import type { Bot, BotList, View } from '../types'

import { browse, openerFor } from './browse'
import type { Browse } from './browse'
import { expired, keepOf } from './ended'
import { KEPT, kept, restored, union } from './kept'
import { toolPr, url } from './pr'
import { allDue, applied, appliedEarly, checksAll, due, gathered, isStale, newest, planned, unchecked } from './refresh'
import { failure, readBots, rlp, switchScope } from './read'
import { drawBand, drawPane } from './draw'
import type { Actions, BandActions } from './draw'
import { stamped } from './stamp'
import { switchArgs } from './switch'
import { openIn, prefer } from './vscode'
import { EMPTY, flipped, isComplete, isEnded, naming, paneShows, shown, without } from './view'
import type { Read } from './view'

const PANE = 'rlp'
const TITLE = 'Review loop'
const COMMAND = 'rlp'
// How often the band looks whether rlp changed what it keeps of a pull
// request: a look at a file's time, which asks neither rlp nor GitHub.
const TICK_MS = 1_500

const view = atom(
  { plugin: 'review-loop', key: 'view' } as const,
  {
    named: [],
    checkout: null,
    ended: {},
    removed: [],
    repos: [],
    entries: {},
    plain: EMPTY,
    selected: null,
    failed: null,
    busy: null,
    offOpen: false,
    legendOpen: false,
    tab: null,
    cli: null,
    limited: null,
  } as View,
  { shape: 'view-12' },
)

// How long merged and closed pull requests stay, in ms, as the user set it.
let stay = Number.POSITIVE_INFINITY

// Keeps the pull requests of the session for a resume, when they changed.
async function keep($: EngineInterface): Promise<void> {
  const next = kept(await $.store.get(KEPT), await $.session.id(), await read($, view), await $.clock.now())
  if (next !== null) await $.store.set(KEPT, next)
}

// When the last refresh of the pull request the pane shows started, by the
// session's clock.
let looked = Number.NEGATIVE_INFINITY
// When the last refresh that looked at all the others started.
let checked = Number.NEGATIVE_INFINITY
let started = 0
let ticking = false

// Reads the pull requests `only`, by default all shown. rlp takes what any
// rlp command, a running watch above all, read of a pull request. Only the
// one the pane shows is read from GitHub again when that is old; of the
// others, the band shows what rlp keeps, however old, but for their state,
// which tells of a merge or a push. So many pull requests cost next to
// nothing while nobody works on them.
// The bots and findings of a pull request, which take more calls to GitHub,
// are read only for an open pane.
async function refresh($: EngineInterface, only?: string[]): Promise<void> {
  const mine = ++started
  const now = await $.clock.now()
  const v = await read($, view)
  const open = await paneUp($)
  const plan = await planned($, v, { now, up: open }, only)
  // An ended pull request in the pane is not read again, so it never grows old.
  if (plan.all || plan.current === null || isEnded(v, plan.current) || plan.reads.includes(plan.current)) looked = now
  if (checksAll(plan)) checked = now
  // The open pane shows at once which bot is on, from the configuration,
  // which rlp reads without GitHub; how they reviewed follows.
  if (open) {
    const fast = await readBots($, null)
    if (fast.list !== null) await update($, view, old => ({ ...old, plain: { ...old.plain, list: fast.list } }))
  }
  const at = { now, keep: stay, up: open }
  const early = (one: Read) => update($, view, old => appliedEarly(old, one, plan, mine, at))
  const got = newest(await gathered($, v, plan, open, early), mine)
  await update($, view, old => applied(old, got, at))
  await keep($)
  // The one that takes the place of a closed one in the open pane was read
  // for the band alone until now.
  const next = paneShows(await read($, view))
  const left = next !== plan.current && got.results.some(r => r.closed && r.pr === plan.current)
  if (open && next !== null && left) await refresh($, [next])
}

// Reads a pull request the pane shows from now on, unless it ended and all of
// it is known.
async function show($: EngineInterface, pr: string): Promise<void> {
  if (!isComplete(await read($, view), pr)) await refresh($, [pr])
}

// Removes ended pull requests from the band and the pane. An open pane on one
// of them goes on to the next.
async function drop($: EngineInterface, prs: string[]): Promise<void> {
  const before = paneShows(await read($, view))
  await update($, view, old => without(old, prs))
  await keep($)
  const next = paneShows(await read($, view))
  if (next !== null && next !== before && (await paneUp($))) void show($, next)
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
  void refresh($, flip?.pr == null ? undefined : [flip.pr])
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

async function paneUp($: EngineInterface): Promise<boolean> {
  return (await $.ui.panes()).some(p => p.id === PANE && p.isShown)
}

// Opens the pane, or the extension for VS Code where the window has it.
function openPane($: EngineInterface, pr: string | null): Promise<void> {
  return openIn($, pr, () => openOwn($, pr))
}

async function openOwn($: EngineInterface, pr: string | null): Promise<void> {
  if (pr !== null) await update($, view, old => ({ ...old, selected: pr }))
  await $.ui.open({ id: PANE, title: TITLE })
  void (pr === null ? refresh($) : show($, pr))
}

// The band's button: opens the pane on `pr`, switches an open pane to it,
// and closes the pane when it shows `pr` already.
async function togglePane($: EngineInterface, pr: string): Promise<void> {
  if ((await paneUp($)) && paneShows(await read($, view)) === pr) return $.ui.close({ id: PANE })
  await openPane($, pr)
}

async function select($: EngineInterface, pr: string): Promise<void> {
  await update($, view, old => ({ ...old, selected: pr }))
  void show($, pr)
}

// Asks GitHub only while a surface draws the session: a terminal, VS Code,
// the desktop or mobile app. A run nobody looks at, such as claude -p, has
// none and asks nothing. The SDK, as VS Code uses it, starts a session that
// is not interactive and attaches its surface later, so this is asked each
// time and not once at the start.
async function look($: EngineInterface, only?: string[]): Promise<void> {
  if ((await $.session.surfaces()).length > 0) await refresh($, only)
}

// Refreshes a pull request as soon as any rlp command, a watch above all,
// changed what it keeps of it. The one the pane shows is also read again once
// what the band shows is over two minutes old, for the parts no command read
// since, and with it those not read yet. The others are looked at every five
// minutes, for a merge or a push without rlp. At a rate limit, all that waits
// for the reset. Ended pull requests leave once their time is over.
async function tick($: EngineInterface): Promise<void> {
  if (ticking) return
  ticking = true
  try {
    const now = await $.clock.now()
    const over = expired((await read($, view)).ended, stay, now)
    if (over.length > 0) await drop($, over)
    const v = await read($, view)
    const changed = await stamped($, v)
    const stale = isStale(v, looked, now)
    if (stale && allDue(v)) return await look($)
    const old = stale ? due(v, await paneUp($)) : []
    const only = union(union(changed, old), unchecked(v, checked, now))
    if (only.length > 0) await look($, only)
  } finally {
    ticking = false
  }
}

/** Takes a pull request that a call of rlp named, and reads it. */
async function take($: EngineInterface, pr: string): Promise<void> {
  const up = await paneUp($)
  await update($, view, old => naming(old, pr, up))
  await keep($)
  void look($, [pr])
}

// What opens a page with `opener`, the program that does so, if there is one.
function browser($: EngineInterface, opener: string[] | null): Browse | null {
  return opener === null ? null : address => browse($, opener, address)
}

// What the buttons of the band do.
function bandActions($: EngineInterface, opener: string[] | null): BandActions {
  return { open: pr => togglePane($, pr), browse: browser($, opener), remove: pr => drop($, [pr]) }
}

// What the buttons of the pane do.
function paneActions($: EngineInterface, opener: string[] | null): Actions {
  return {
    select: pr => select($, pr),
    browse: browser($, opener),
    toggle: (bot, list) => toggle($, bot, list),
    reset: () => reset($),
    fold: () => update($, view, old => ({ ...old, offOpen: !old.offOpen })),
    remove: pr => drop($, [pr]),
    legend: () => update($, view, old => ({ ...old, legendOpen: !old.legendOpen })),
    tab: tab => update($, view, old => ({ ...old, tab })),
  }
}

export const register: Register = (on, options) => {
  stay = keepOf(options.keepMerged)
  prefer(options.pane)

  on('session.start', async ($, e, next) => {
    await $.command.register({
      name: COMMAND,
      description: 'Show the checks, findings and review bots of a pull request, and switch the bots on or off',
    })
    // The pull requests of the session before a resume come back.
    const { named, ended, removed } = restored(await $.store.get(KEPT), await $.session.id())
    await update($, view, old => ({
      ...old,
      named: union(old.named, named),
      ended: { ...ended, ...old.ended },
      removed: union(old.removed, removed),
    }))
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

    return { text: 'Review loop opened.' }
  })

  // A call of rlp names a pull request the session works on, and may have
  // changed what it shows. The pull request is taken before the call runs,
  // so a long one such as rlp watch shows it while it runs.
  on('tool.call', async ($, e, next) => {
    const named = toolPr(e as { tool: string; command?: unknown; pr?: unknown })
    if (named !== undefined && named !== null) await take($, named)
    const ran = await next(e)
    // The call's result does not wait for GitHub.
    // One without a pull request, such as a switch of a bot, may concern all.
    if (named !== undefined) void look($, named === null ? undefined : [named])

    return ran
  })

  // A line per pull request above the prompt, each with a button that opens
  // the pane on it, and an ended one with a button that removes it.
  on('ui.render', { component: 'AbovePrompt' }, async ($, e, next) => {
    const v = await read($, view)
    const hidden = e.props.hasSurvey || shown(v).length === 0

    return hidden
      ? next(e)
      : drawBand($.ui.resolve(e), v, bandActions($, await openerFor($, e.surface)), e.surface)
  })

  on('ui.render', { component: 'Pane', requestId: PANE }, async ($, e) =>
    drawPane($.ui.resolve(e), await read($, view), paneActions($, await openerFor($, e.surface)), {
      surface: e.surface,
      columns: e.props.bodyColumns,
    }))
}
