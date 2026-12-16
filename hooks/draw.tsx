import type { EngineInterface } from 'claude-code'

import type { Bot, BotList, View } from '../types'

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

// A line per pull request, each with its name linked to its page and a
// button that opens the pane on it.
export function drawBand(el: Elements, v: View, open: (pr: string) => unknown) {
  const { Box, Text, Button, Link } = el

  return (
    <Box flexDirection="column">
      {shown(v).map(pr => (
        <Box key={pr} flexDirection="row" gap={1}>
          <Text bold color={prTone(v.entries[pr])}>
            <Link href={url(pr)}>{short(pr, v.repos)}</Link>
          </Text>
          {parts(el, line(v.entries[pr]), pr)}
          <Button key={`open:${pr}`} plain label="bots" onPress={() => open(pr)}>
            <Text backgroundColor="text" color="inverseText" bold>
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
              <Text backgroundColor="text" color="inverseText" bold>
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

// The bots of one pull request: the active ones with their reviews, then
// those switched off; each a button that switches it.
export function drawPane(el: Elements, v: View, act: Actions) {
  const { Box, Text, Button } = el
  const prs = shown(v)
  const pr = paneShows(v)
  const entry = pr === null ? v.plain : v.entries[pr]
  const { list, error, reading } = paneList(v, pr)

  return (
    <Box flexDirection="column">
      {prs.length > 1 && (
        <Box flexDirection="row" gap={1}>
          {prs.map(other => (
            <Button
              key={`pr:${other}`}
              label={other}
              dimColor={other !== pr}
              onPress={() => act.select(other)}
            />
          ))}
        </Box>
      )}
      <Box flexDirection="row" gap={1}>
        <Text bold color={pr === null ? undefined : prTone(entry)}>
          {pr ?? 'No pull request yet'}
        </Text>
        {entry?.ready != null && parts(el, status(entry.ready), 'status')}
      </Box>
      {list === null && error === null && <Text dimColor>…</Text>}
      {list !== null && reading && <Text dimColor>reading the reviews from GitHub…</Text>}
      {list !== null && drawBots(el, list, v, act)}
      {list?.warning !== undefined && <Text dimColor>{list.warning}</Text>}
      {v.failed !== null && <Text dimColor>{v.failed}</Text>}
      {error !== null && <Text dimColor>{error}</Text>}
    </Box>
  )
}
