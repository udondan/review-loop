import type { EngineInterface } from 'claude-code'

import type { Bot, BotList, Tab, View } from '../types'

import { tabOf, versions } from './rows'
import { drawChecks, drawFindings, drawTabs } from './tabs'
import { line, prTone, row, status } from './text'
import type { Part } from './text'
import { paneList, paneShows, shown } from './view'

type Elements = ReturnType<EngineInterface['ui']['resolve']>

/** What a press in the pane does. */
export type Actions = {
  select: (pr: string) => unknown
  toggle: (bot: Bot, list: BotList) => unknown
  reset: () => unknown
  /** Shows or hides the bots that are off. */
  fold: () => unknown
  /** Shows a tab. */
  tab: (tab: Tab) => unknown
}

function parts({ Text }: Elements, list: Part[], at: string) {
  return list.map((part, i) =>
    part.chip === true ? (
      <Text key={`${at}:${i}`} color={part.color} inverse bold wrap="truncate-end">
        {` ${part.text} `}
      </Text>
    ) : (
      <Text key={`${at}:${i}`} color={part.color} wrap="truncate-end">
        {part.text}
      </Text>
    ),
  )
}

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

// A line per pull request, each with its name linked to its page and a
// button that opens the pane on it. The names, the badges of one kind and
// the buttons stand in columns of one width, a badge a line lacks as a gap.
export function drawBand(el: Elements, v: View, open: (pr: string) => unknown) {
  const { Box, Text, Button, Link } = el
  const prs = shown(v)
  const lines = new Map(prs.map(pr => [pr, line(v.entries[pr])]))
  const slots = columns([...lines.values()])
  const width = (slot: string) =>
    Math.max(0, ...[...lines.values()].map(list => list.find(p => p.slot === slot)?.text.length ?? 0))
  const widths = new Map(slots.map(slot => [slot, width(slot)]))
  const names = Math.max(0, ...prs.map(pr => short(pr, v.repos).length))
  const cells = (pr: string, list: Part[]) => {
    // A line without slots, such as an error, is not put in columns.
    if (!list.some(part => part.slot !== undefined)) return parts(el, list, pr)

    return slots.map(slot => {
      const part = list.find(p => p.slot === slot)
      const w = widths.get(slot) ?? 0
      if (part === undefined) return <Text key={`${pr}:${slot}`}>{' '.repeat(w + 2)}</Text>

      return (
        <Text key={`${pr}:${slot}`} color={part.color} inverse bold wrap="truncate-end">
          {` ${part.text.padEnd(w)} `}
        </Text>
      )
    })
  }

  return (
    <Box flexDirection="column">
      {prs.map(pr => (
        <Box key={pr} flexDirection="row" gap={1}>
          <Text bold color={prTone(v.entries[pr])}>
            <Link href={url(pr)}>{short(pr, v.repos)}</Link>
            {' '.repeat(names - short(pr, v.repos).length)}
          </Text>
          {cells(pr, lines.get(pr) ?? [])}
          <Button key={`open:${pr}`} plain label="bots" onPress={() => open(pr)}>
            <Text inverse bold>
              {' bots '}
            </Text>
          </Button>
        </Box>
      ))}
    </Box>
  )
}

// The rows of bots in the pane, their names and states in columns: each a
// button that switches its bot.
function drawRows(el: Elements, bots: Bot[], v: View, act: Actions, list: BotList) {
  const { Text, Button } = el
  const rows = bots.map(bot => ({ bot, parts: row(bot, v.busy === bot.bot) }))
  const width = (i: number) => Math.max(0, ...rows.map(r => r.parts[i]?.text.length ?? 0))
  const widths = [width(0), width(1)]

  return rows.map(({ bot, parts: cells }) => (
    <Button key={bot.bot} plain label={bot.bot} onPress={() => act.toggle(bot, list)}>
      {cells.map((part, i) => (
        <Text key={`part:${i}`} color={part.color}>
          {`${i === 0 ? '' : '  '}${i < cells.length - 1 ? part.text.padEnd(widths[i] ?? 0) : part.text}`}
        </Text>
      ))}
    </Button>
  ))
}

// The bots of a list in two parts, active and off, each after a blank line.
// The bots that are off show only when unfolded; those that never reviewed
// share one line.
function drawBots(el: Elements, list: BotList, v: View, act: Actions) {
  const { Box, Text, Button } = el
  const on = list.bots.filter(bot => bot.active !== 'off')
  const off = list.bots.filter(bot => bot.active === 'off')
  const seen = off.filter(bot => bot.review !== undefined || v.busy === bot.bot)
  const quiet = off.filter(bot => !seen.includes(bot))

  return (
    <Box flexDirection="column" marginTop={1}>
      {(on.length > 0 || list.source === 'local') && (
        <Box flexDirection="row" gap={1}>
          <Text bold dimColor>ACTIVE</Text>
          {list.source === 'local' && <Text dimColor>(this checkout only)</Text>}
          {list.source === 'local' && (
            <Button key="reset" plain label="reset" onPress={() => act.reset()}>
              <Text inverse bold>
                {' ↺ reset '}
              </Text>
            </Button>
          )}
        </Box>
      )}
      {drawRows(el, on, v, act, list)}
      {off.length > 0 && (
        <Box marginTop={on.length > 0 ? 1 : 0}>
          <Button key="fold" plain label="off" onPress={() => act.fold()}>
            <Text bold dimColor>{`${v.offOpen ? '▾' : '▸'} OFF (${off.length})`}</Text>
          </Button>
        </Box>
      )}
      {v.offOpen && drawRows(el, seen, v, act, list)}
      {v.offOpen && quiet.length > 0 && (
        <Box flexDirection="row" gap={2} flexWrap="wrap">
          {quiet.map(bot => (
            <Button key={bot.bot} plain label={bot.bot} onPress={() => act.toggle(bot, list)}>
              <Text dimColor>{`○ ${bot.bot}`}</Text>
            </Button>
          ))}
        </Box>
      )}
    </Box>
  )
}

// The bots of a pull request, or of the configuration while there is none,
// and why they could not be read.
function drawBotsTab(el: Elements, v: View, act: Actions, pr: string | null) {
  const { Box, Text } = el
  const { list, error, reading } = paneList(v, pr)

  return (
    <Box flexDirection="column">
      {list === null && error === null && <Text dimColor>…</Text>}
      {list !== null && reading && <Text dimColor>reading the reviews from GitHub…</Text>}
      {list !== null && drawBots(el, list, v, act)}
      {list?.warning !== undefined && <Text dimColor>{list.warning}</Text>}
      {error !== null && <Text dimColor>{error}</Text>}
    </Box>
  )
}

// The pane on one pull request: a button for each shown, if there are
// several; its state; then a tab of its checks, its findings or its bots.
// Without a pull request, the bots of the configuration.
export function drawPane(el: Elements, v: View, act: Actions) {
  const { Box, Text, Button } = el
  const prs = shown(v)
  const pr = paneShows(v)
  const entry = pr === null ? v.plain : v.entries[pr]
  const tab = pr === null ? 'bots' : tabOf(v, entry)
  const footer = versions(v.cli)

  return (
    <Box flexDirection="column">
      {prs.length > 1 && (
        <Box flexDirection="row" gap={1}>
          {prs.map(other => (
            <Button
              key={`pr:${other}`}
              label={short(other, v.repos)}
              dimColor={other !== pr}
              onPress={() => act.select(other)}
            />
          ))}
        </Box>
      )}
      <Box flexDirection="row" gap={1}>
        {/* The buttons name the pull request already. */}
        {prs.length < 2 && (
          <Text bold color={pr === null ? undefined : prTone(entry)}>
            {pr === null ? 'No pull request yet' : short(pr, v.repos)}
          </Text>
        )}
        {entry?.ready != null && parts(el, status(entry.ready), 'status')}
      </Box>
      {pr !== null && drawTabs(el, entry, tab, act.tab)}
      {tab === 'checks' && drawChecks(el, entry)}
      {tab === 'findings' && drawFindings(el, entry)}
      {tab === 'bots' && drawBotsTab(el, v, act, pr)}
      {v.failed !== null && <Text dimColor>{v.failed}</Text>}
      <Box marginTop={1}>
        <Text color={footer.color} dimColor={footer.color === 'subtle'}>
          {footer.text}
        </Text>
      </Box>
    </Box>
  )
}
