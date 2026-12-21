import type { EngineInterface } from 'claude-code'

import type { Bot, BotList, Tab, View } from '../types'

import { clip } from './clip'
import { tabOf, versions } from './rows'
import { drawChecks, drawFindings, drawTabs } from './tabs'
import { limitLine, line, merge, prTone, row } from './text'
import type { Part } from './text'
import { isEnded, paneList, paneShows, shown } from './view'

type Elements = ReturnType<EngineInterface['ui']['resolve']>

/** What a press in the pane does. */
export type Actions = {
  select: (pr: string) => unknown
  toggle: (bot: Bot, list: BotList) => unknown
  reset: () => unknown
  /** Shows or hides the bots that are off. */
  fold: () => unknown
  /** Shows or hides what the signs mean. */
  legend: () => unknown
  /** Removes a merged or closed pull request from the band and the pane. */
  remove: (pr: string) => unknown
  /** Shows a tab. */
  tab: (tab: Tab) => unknown
}

// A badge: its text on its color. What its signs mean shows under it on
// hover, where the surface draws hover (VS Code does not yet).
function chip({ Box, Text }: Elements, key: string, part: Part) {
  return (
    <Box key={key} backgroundColor={part.color ?? 'subtle'} paddingLeft={1} paddingRight={1}>
      <Text color="inverseText" bold wrap="truncate-end">
        {part.text}
      </Text>
      {part.legend !== undefined && (
        <Box
          position="absolute"
          top={1}
          left={0}
          display="none"
          hover={{ display: 'flex' }}
          flexDirection="column"
          backgroundColor="userMessageBackground"
          borderStyle="round"
          borderColor="subtle"
          paddingLeft={1}
          paddingRight={1}
        >
          {part.legend.map(text => (
            <Text key={text} wrap="truncate-end">
              {text}
            </Text>
          ))}
        </Box>
      )}
    </Box>
  )
}

// What the signs of the band and the tabs mean: behind a button of the pane,
// since VS Code shows no tooltip on hover.
export const LEGEND: [string, string][] = [
  ['🔴', 'failed, open'],
  ['🟡', 'running, waiting'],
  ['🟢', 'passed, fixed'],
  ['⚪', 'rejected, unknown'],
  ['✓', 'done, passed'],
  ['✗', 'findings, failed'],
  ['⏳', 'waiting, running'],
  ['👀', 'reviewing'],
  ['?', 'unknown'],
  ['⏸', 'over quota'],
  ['❗', 'failed'],
  ['🚫', 'declined'],
  ['💥', 'conflict with its base'],
  ['⏬', 'behind its base'],
  ['💬', 'open threads of people'],
]

// A pull request's page on GitHub.
function url(pr: string): string {
  const [repo, number] = pr.split('#')

  return `https://github.com/${repo}/pull/${number}`
}

// How the band names a pull request: by its number alone when it belongs to
// a remote of the checkout, else with its repository.
export function short(pr: string, repos: string[]): string {
  const [repo, number] = pr.split('#')

  return repos.includes(repo?.toLowerCase() ?? '') ? `#${number}` : pr
}

// The columns of the band: every slot of its lines, so a slot one line
// lacks keeps its place in the others. The badges of what keeps a pull
// request waiting come first, by their place in the line, then the bots in
// the order they first come.
export function columns(lines: Part[][]): string[] {
  const slots = [...new Set(lines.flat().flatMap(part => (part.slot === undefined ? [] : [part.slot])))]
  const rank = (slot: string) => (slot.startsWith('status:') ? Number(slot.slice(7)) : Infinity)

  return slots.sort((a, b) => rank(a) - rank(b))
}

// How high a line of the band is, in lines: off the terminal a button is
// taller than a line of text, and every cell of a line takes its height, so
// the cells of the columns stay in line.
function rowHeight(surface: string | undefined): number {
  return surface === undefined || surface === 'terminal' ? 1 : 1.6
}

// What the name column of the band keeps beside the longest number: a space
// and the ellipsis of a cut title, so the cut never reaches the number.
const TAIL = 2

// How the band names a pull request: its number, linked to its page, and its
// title, dim, which gives way at its end where the band is too narrow. The
// number is never cut, and nothing is left between it and the badges.
function bandName({ Text, Link }: Elements, v: View, pr: string) {
  const title = v.entries[pr]?.ready?.title ?? ''

  return (
    <Text wrap="truncate-end">
      <Text bold color={prTone(v.entries[pr])}>
        <Link href={url(pr)}>{short(pr, v.repos)}</Link>
      </Text>
      {title !== '' && <Text dimColor> {title}</Text>}
    </Text>
  )
}

// A line per pull request, each with its name and title and a button that
// opens the pane on it. The band is laid out in columns, since
// off the terminal the text is proportional and spaces line nothing up: the
// names, the badges of one slot and the buttons each stand in a column, as
// wide as its widest cell, every badge filling it; a badge a line lacks
// leaves a gap. The columns do not wrap: where the band is too narrow, VS
// Code would move them below every line, away from their pull requests; it
// cuts them at the edge instead. While GitHub's rate limit is used up, a line
// under them says so, since they may be out of date.
export function drawBand(el: Elements, v: View, open: (pr: string) => unknown, surface?: string) {
  const { Box, Text, Button, Link } = el
  const prs = shown(v)
  const lines = new Map(prs.map(pr => [pr, line(v.entries[pr])]))
  const height = rowHeight(surface)
  const cell = (key: string, content: ReturnType<typeof Text>) => (
    <Box key={key} height={height} flexDirection="column" justifyContent="center" alignItems="stretch">
      {content}
    </Box>
  )
  const badge = (key: string, part: Part | undefined) => {
    if (part === undefined) return <Text> </Text>
    if (part.chip !== true) {
      return (
        <Text color={part.color} wrap="truncate-end">
          {part.text}
        </Text>
      )
    }

    return chip(el, `badge:${key}`, part)
  }

  return (
    <Box flexDirection="column">
      <Box flexDirection="row" flexWrap="nowrap" gap={1}>
        <Box
          key="names"
          flexDirection="column"
          flexShrink={1}
          minWidth={Math.max(0, ...prs.map(pr => short(pr, v.repos).length)) + TAIL}
          overflow="hidden"
        >
          {prs.map(pr => cell(`name:${pr}`, bandName(el, v, pr)))}
        </Box>
        {columns([...lines.values()]).map(slot => (
          <Box key={`slot:${slot}`} flexDirection="column" alignItems="stretch" flexShrink={0}>
            {prs.map(pr => cell(`${slot}:${pr}`, badge(`${slot}:${pr}`, lines.get(pr)?.find(p => p.slot === slot))))}
          </Box>
        ))}
        <Box flexDirection="column" flexShrink={0}>
          {prs.map(pr =>
            cell(`open:${pr}`, <Button key={`open:${pr}`} plain label="➜]" onPress={() => open(pr)} />),
          )}
        </Box>
      </Box>
      {v.limited !== null && <Text color="warning">{limitLine(v.limited)}</Text>}
    </Box>
  )
}

// The rows of bots in the pane in columns: name, the sign and word of its
// state, its reviews, and a button that switches it. Every cell is one
// height, since a button is taller than a line of text. The bots of a pull
// request that `ended` have no such button.
type Rows = { v: View; act: Actions; list: BotList; height: number; ended: boolean }

function drawRows(el: Elements, bots: Bot[], { v, act, list, height, ended }: Rows) {
  const { Box, Text, Button } = el
  if (bots.length === 0) return null
  const rows = bots.map(bot => {
    const [name, ...rest] = row(bot, v.busy === bot.bot)
    return { bot, parts: [name, { text: origin(bot, list), color: 'subtle' as const }, ...rest] }
  })
  const column = (at: string, i: number, last = false) => (
    <Box
      key={at}
      flexDirection="column"
      alignItems={i === 2 ? 'center' : undefined}
      flexShrink={last ? 1 : 0}
      minWidth={last ? 0 : undefined}
      overflow={last ? 'hidden' : undefined}
    >
      {rows.map(({ bot, parts: cells }) => {
        const part = cells[i]

        return (
          <Box key={`${at}:${bot.bot}`} height={height} flexDirection="column" justifyContent="center">
            <Text bold={i === 0} color={part?.color} wrap="truncate-end">
              {part?.text ?? ' '}
            </Text>
          </Box>
        )
      })}
    </Box>
  )

  return (
    <Box key={`table:${bots[0]?.bot}`} flexDirection="row" flexWrap="nowrap" gap={2}>
      {column('name', 0)}
      {column('origin', 1)}
      {column('sign', 2)}
      {column('state', 3)}
      {column('details', 4, true)}
      {!ended && (
        <Box key="switch" flexDirection="column" flexShrink={0}>
          {rows.map(({ bot }) => (
            <Box key={`switch:${bot.bot}`} height={height} flexDirection="column" justifyContent="center">
              <Button
                key={bot.bot}
                label={bot.active === 'off' ? 'turn on' : 'turn off'}
                dimColor
                onPress={() => act.toggle(bot, list)}
              />
            </Box>
          ))}
        </Box>
      )}
    </Box>
  )
}

// Where the state of a bot comes from: a label of the pull request, or the
// list of the bots chosen, if any.
function origin(bot: Bot, list: BotList): string {
  if (bot.label === true) return 'label'
  return list.source === 'default' ? '–' : list.source
}

// The bots of a list in two parts, active and off, each after a blank line.
// The bots that are off show only when unfolded; those that never reviewed
// share one line. Of a pull request that ended, only the active ones show.
function drawBots(el: Elements, rows: Rows) {
  const { v, act, list, height, ended } = rows
  const { Box, Text, Button } = el
  const on = list.bots.filter(bot => bot.active !== 'off')
  const off = ended ? [] : list.bots.filter(bot => bot.active === 'off')
  const seen = off.filter(bot => bot.review !== undefined || v.busy === bot.bot)
  const quiet = off.filter(bot => !seen.includes(bot))

  return (
    <Box flexDirection="column" marginTop={1}>
      {(on.length > 0 || list.source === 'local') && (
        <Box flexDirection="row" flexWrap="wrap" columnGap={1}>
          <Box {...centered(height)}>
            <Text bold dimColor>ACTIVE</Text>
          </Box>
          {list.source === 'local' && (
            <Box {...centered(height)}>
              <Text dimColor>(this checkout only)</Text>
            </Box>
          )}
          {list.source === 'local' && (
            <Box {...centered(height)}>
              <Button key="reset" label="↺ reset" dimColor onPress={() => act.reset()} />
            </Box>
          )}
        </Box>
      )}
      {drawRows(el, on, rows)}
      {off.length > 0 && (
        <Box marginTop={on.length > 0 ? 1 : 0} {...centered(height)}>
          <Button key="fold" label={`${v.offOpen ? '▾' : '▸'} off (${off.length})`} dimColor onPress={() => act.fold()} />
        </Box>
      )}
      {v.offOpen && drawRows(el, seen, rows)}
      {v.offOpen && quiet.length > 0 && (
        <Box flexDirection="row" gap={1} flexWrap="wrap" marginTop={1}>
          {quiet.map(bot => (
            <Box key={`quiet:${bot.bot}`} {...centered(height)}>
              <Button key={bot.bot} label={`+ ${bot.bot}`} dimColor onPress={() => act.toggle(bot, list)} />
            </Box>
          ))}
        </Box>
      )}
    </Box>
  )
}

// The bots of a pull request, or of the configuration while there is none,
// and why they could not be read.
function drawBotsTab(el: Elements, v: View, act: Actions, pr: string | null, height: number) {
  const { Box, Text } = el
  const { list, error, reading } = paneList(v, pr)

  return (
    <Box flexDirection="column">
      {list === null && error === null && <Text dimColor>…</Text>}
      {list !== null && reading && <Text dimColor>reading the reviews from GitHub…</Text>}
      {list?.warnings?.map(warning => (
        <Text key={`warning:${warning}`} color="warning">
          ⚠ {warning}
        </Text>
      ))}
      {list !== null && drawBots(el, { v, act, list, height, ended: isEnded(v, pr) })}
      {list?.warning !== undefined && <Text dimColor>{list.warning}</Text>}
      {error !== null && <Text dimColor>{error}</Text>}
    </Box>
  )
}

/** Where the pane is drawn, and how many columns it has. */
export type Room = { surface?: string; columns: number }

// The props of a Box of a fixed height with its content in the middle. A
// button in a row stays at the top there, whatever `alignItems` says, so the
// Box is a column. VS Code draws the buttons of a pane flatter once its content
// no longer fits, except in such a Box, so without it the pane would jump.
function centered(height: number) {
  return { height, flexDirection: 'column', justifyContent: 'center' } as const
}

// What a button takes beside its label: `[ ` and ` ]`.
const CHROME = 4

// What the button that removes a pull request takes: a gap, its sign and its
// frame.
const REMOVE = 6

// A pull request in the list of the pane: its number, whether it was merged
// or closed, and as much of its title as fits into `columns`.
function named(v: View, pr: string, columns: number): string {
  const name = short(pr, v.repos)
  const ready = v.entries[pr]?.ready
  const lead = ready?.closed === true ? `${name} ${ready.merged === true ? 'merged' : 'closed'} ·` : name
  const room = columns - CHROME - (isEnded(v, pr) ? REMOVE : 0)
  const title = clip(ready?.title ?? '', room - lead.length - 1)

  return title === '' ? lead.replace(/ ·$/, '') : `${lead} ${title}`
}

// The pull requests of the pane, each a button with its title in a line of
// its own; an ended one has a button that removes it at the end of its line.
// The line does not wrap, and the title gives way where it is too narrow, so
// that button stays beside its own pull request: VS Code would otherwise move
// it below, and a button is never narrower than its label there.
function drawList(el: Elements, v: View, act: Actions, columns: number, height: number) {
  const { Box, Text, Button } = el
  const pr = paneShows(v)

  return (
    <Box flexDirection="column">
      {shown(v).map(other => {
        const label = named(v, other, columns)

        return (
          <Box
            key={`line:${other}`}
            flexDirection="row"
            flexWrap="nowrap"
            gap={1}
            height={height}
            alignItems="center"
          >
            <Box flexShrink={1} minWidth={0} overflow="hidden">
              <Button
                key={`pr:${other}`}
                label={label}
                variant={other === pr ? 'primary' : 'secondary'}
                dimColor={other !== pr}
                onPress={() => act.select(other)}
              >
                <Text wrap="truncate-end">{label}</Text>
              </Button>
            </Box>
            {isEnded(v, other) && (
              <Box flexShrink={0}>
                <Button key={`remove:${other}`} label="✕" dimColor onPress={() => act.remove(other)} />
              </Box>
            )}
          </Box>
        )
      })}
    </Box>
  )
}

// The link to a pull request in the heading: its number, its title, which
// alone gives way where the line is too narrow, and an arrow. The line does
// not wrap, or VS Code would set each part below the other.
function heading({ Box, Text, Link }: Elements, v: View, pr: string) {
  const name = short(pr, v.repos)
  const title = v.entries[pr]?.ready?.title ?? ''
  const color = prTone(v.entries[pr])
  const link = (key: string, text: string) => (
    <Box key={key} flexShrink={0}>
      <Text bold color={color}>
        <Link href={url(pr)}>{text}</Link>
      </Text>
    </Box>
  )
  if (title === '') return [link('link', `${name} ↗`)]

  return [
    link('link', name),
    <Box key="title" flexShrink={1} minWidth={0}>
      <Text bold color={color} wrap="truncate-end">
        <Link href={url(pr)}>{title}</Link>
      </Text>
    </Box>,
    link('arrow', '↗'),
  ]
}

// The pane on one pull request: a list of those shown, if there are
// several or one that ended; its state; then a tab of its checks, its findings or its bots.
// Without a pull request, the bots of the configuration.
export function drawPane(el: Elements, v: View, act: Actions, room: Room) {
  const { Box, Text, Button } = el
  const prs = shown(v)
  const pr = paneShows(v)
  const entry = pr === null ? v.plain : v.entries[pr]
  const tab = pr === null ? 'bots' : tabOf(v, entry, isEnded(v, pr))
  const footer = versions(v.cli)
  const height = rowHeight(room.surface)
  const listed = prs.length > 1 || prs.some(one => isEnded(v, one))

  return (
    <Box flexDirection="column">
      {listed && drawList(el, v, act, room.columns, height)}
      <Box flexDirection="row" flexWrap="nowrap" gap={1} alignItems="center" marginTop={listed ? 1 : 0}>
        {pr === null ? (
          <Text bold>No active pull request in this session</Text>
        ) : (
          [
            ...(entry?.ready == null ? [] : merge(entry.ready, true)).map((part, i) => (
              <Box key={`state:${i}`} flexShrink={0}>
                {chip(el, `merge:${i}`, part)}
              </Box>
            )),
            ...heading(el, v, pr),
          ]
        )}
      </Box>
      {pr !== null && drawTabs(el, entry, tab, act.tab, height)}
      {tab === 'checks' && drawChecks(el, entry)}
      {tab === 'findings' && drawFindings(el, entry)}
      {tab === 'bots' && drawBotsTab(el, v, act, pr, height)}
      {v.failed !== null && <Text dimColor>{v.failed}</Text>}
      <Box flexDirection="column" marginTop={1}>
        <Box flexDirection="row" flexWrap="wrap" columnGap={2}>
          <Box {...centered(height)}>
            <Text color={footer.color} dimColor={footer.color === 'subtle'}>
              {footer.text}
            </Text>
          </Box>
          {pr !== null && (
            <Box {...centered(height)}>
              <Button key="legend" label={`${v.legendOpen ? '▾' : '▸'} legend`} dimColor onPress={() => act.legend()} />
            </Box>
          )}
        </Box>
        {pr !== null && v.legendOpen && (
          <Box flexDirection="row" gap={1} marginTop={1}>
            <Box flexDirection="column" alignItems="center" flexShrink={0}>
              {LEGEND.map(([sign]) => (
                <Text key={`sign:${sign}`} dimColor>
                  {sign}
                </Text>
              ))}
            </Box>
            <Box flexDirection="column">
              {LEGEND.map(([sign, meaning]) => (
                <Text key={`meaning:${sign}`} dimColor>
                  {meaning}
                </Text>
              ))}
            </Box>
          </Box>
        )}
      </Box>
    </Box>
  )
}
