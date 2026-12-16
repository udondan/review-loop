import type { EngineInterface } from 'claude-code'

import type { Bot, BotList, View } from '../types'

import { line, prTone, row, SOURCE, status } from './text'
import type { Part } from './text'
import { paneShows, shown } from './view'

type Elements = ReturnType<EngineInterface['ui']['resolve']>

/** What a press in the pane does. */
export type Actions = {
  select: (pr: string) => unknown
  toggle: (bot: Bot, list: BotList) => unknown
  reset: () => unknown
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

// A line per pull request, each with a button that opens the pane on it.
export function drawBand(el: Elements, v: View, open: (pr: string) => unknown) {
  const { Box, Text, Button } = el

  return (
    <Box flexDirection="column">
      {shown(v).map(pr => (
        <Box key={pr} flexDirection="row" gap={1}>
          <Text bold color={prTone(v.entries[pr])}>
            {pr}
          </Text>
          {parts(el, line(v.entries[pr]), pr)}
          <Button key={`open:${pr}`} plain label="[bots]" onPress={() => open(pr)} />
        </Box>
      ))}
    </Box>
  )
}

// The bots of one pull request, each a button that switches it.
export function drawPane(el: Elements, v: View, act: Actions) {
  const { Box, Text, Button } = el
  const prs = shown(v)
  const pr = paneShows(v)
  const entry = pr === null ? v.plain : v.entries[pr]
  const list = entry?.list ?? null
  const error = entry?.listError ?? null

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
      {list !== null && <Text dimColor>{SOURCE[list.source]}</Text>}
      {list?.bots.map(bot => (
        <Button key={bot.bot} onPress={() => act.toggle(bot, list)}>
          {row(bot).map((part, i) => (
            <Text key={`part:${i}`} color={part.color}>
              {i === 0 ? part.text : `  ${part.text}`}
            </Text>
          ))}
        </Button>
      ))}
      {list?.source === 'local' && (
        <Button key="reset" label="Forget the local choice" onPress={() => act.reset()} />
      )}
      {list?.warning !== undefined && <Text dimColor>{list.warning}</Text>}
      {v.failed !== null && <Text dimColor>{v.failed}</Text>}
      {error !== null && <Text dimColor>{error}</Text>}
    </Box>
  )
}
