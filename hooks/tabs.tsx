import type { EngineInterface } from 'claude-code'

import type { Entry, Tab } from '../types'

import type { Browse } from './browse'
import { checkRows, findingRows, openCount } from './rows'
import { dots, line } from './text'
import type { Row } from './rows'

type Elements = ReturnType<EngineInterface['ui']['resolve']>

// The names of the tabs, each with what it holds counted by color: the
// checks that failed, run and passed; the findings open, fixed and
// rejected; the active bots by how they stand.
function names(entry: Entry | undefined): Record<Tab, string> {
  const ready = entry?.ready
  const rows = findingRows(entry?.report ?? null, ready?.open_threads)
  const bots = line(entry).filter(part => part.slot?.startsWith('bot:') === true)
  const tones = ['error', 'warning', 'success', 'subtle'] as const
  const name = (label: string, counts: string) => (counts === '' ? label : `${label}  ${counts}`)

  return {
    checks: name(
      'Checks',
      dots([
        ['error', ready?.checks.filter(check => check.state === 'failure').length ?? 0],
        ['warning', ready?.checks.filter(check => check.state === 'pending').length ?? 0],
        ['success', ready?.passed?.filter(check => check.skipped !== true).length ?? 0],
      ]),
    ),
    findings: name(
      'Findings',
      dots([
        ['error', openCount(entry)],
        ['success', rows.filter(row => row.cells[1]?.text === 'fixed').length],
        ['subtle', rows.filter(row => row.cells[1]?.text === 'rejected').length],
      ]),
    ),
    bots: name('Bots', dots(tones.map(tone => [tone, bots.filter(part => (part.color ?? 'subtle') === tone).length]))),
  }
}

// A button per tab: the one shown is the primary one, the others dim.
// Each stands in a Box of a fixed `height`: VS Code draws the buttons of a pane
// flatter once its content no longer fits, except in such a Box, so the tabs
// would jump as the list below them grows.
export function drawTabs(
  el: Elements,
  entry: Entry | undefined,
  shown: Tab,
  choose: (tab: Tab) => unknown,
  height: number,
) {
  const { Box, Button } = el
  const label = names(entry)

  return (
    <Box flexDirection="row" flexWrap="wrap" columnGap={1} marginTop={1}>
      {(['checks', 'findings', 'bots'] as const).map(tab => (
        <Box key={`cell:${tab}`} height={height} flexShrink={0} flexDirection="column" justifyContent="center">
          <Button
            key={`tab:${tab}`}
            label={label[tab]}
            variant={tab === shown ? 'primary' : 'secondary'}
            dimColor={tab !== shown}
            onPress={() => choose(tab)}
          />
        </Box>
      ))}
    </Box>
  )
}

// The least a column that gives way keeps, in columns: of a note a commit, of
// a name a few letters.
const COMMIT = 7
const NAME = 4

// How long the longest text of a column is.
function longest(rows: Row[], i: number): number {
  return Math.max(0, ...rows.map(row => row.cells[i]?.text.length ?? 0))
}

// How a column gives way where the pane is narrow: the one at `shrink` does,
// and the `note` sooner, each down to its least; the others keep their width.
function giving(rows: Row[], i: number, shrink: number, note?: number) {
  if (i !== shrink && i !== note) return { flexShrink: 0 }
  const [flexShrink, least] = i === note ? [3, COMMIT] : [1, NAME]

  return { flexShrink, minWidth: Math.min(least, longest(rows, i)), overflow: 'hidden' } as const
}

// A cell linked to its page: with `browse`, a button that opens it. Checks and
// bots choose these addresses, so only a web page goes to the program that
// opens it; the rest stays a link.
function drawLinked(
  el: Elements,
  key: string,
  cell: Row['cells'][number] | undefined,
  page: string,
  browse: Browse | null,
) {
  const { Box, Button, Link, Text } = el
  const text = cell?.text ?? ''
  if (browse === null || !/^https?:\/\//.test(page)) {
    return (
      <Text key={key} color={cell?.color} wrap="truncate-end">
        <Link href={page}>{text}</Link>
      </Text>
    )
  }

  return (
    <Box key={key} height={1} overflow="hidden">
      <Button key={`page:${key}`} plain onPress={() => browse(page)}>
        <Text color={cell?.color} wrap="truncate-end">
          {text}
        </Text>
      </Button>
    </Box>
  )
}

// The name of a table, which its keys begin with, and its columns that give way.
type Table = { at: string; shrink: number; note?: number }

// Rows in columns, a Box per column: off the terminal the text is
// proportional, and spaces would line nothing up. The first column holds
// the signs, centered; a row with a page links one cell to it. The columns do
// not wrap, or VS Code would move them below each other where the pane is
// narrow. Instead the column at `shrink`, which holds the long texts, gives
// way and cuts them, and so does the `note` at the end, sooner, but never
// below the room of a commit.
function drawTable(el: Elements, rows: Row[], browse: Browse | null, { at, shrink, note }: Table) {
  const { Box, Text } = el
  const count = Math.max(0, ...rows.map(row => row.cells.length))

  return (
    <Box key={`${at}:table`} flexDirection="row" flexWrap="nowrap" gap={2} marginTop={1}>
      {[...Array(count).keys()].map(i => (
        <Box
          key={`${at}:col:${i}`}
          flexDirection="column"
          alignItems={i === 0 ? 'center' : undefined}
          {...giving(rows, i, shrink, note)}
          flexGrow={i === count - 1 ? 1 : 0}
        >
          {rows.map((row, n) => {
            const cell = row.cells[i]
            if (i === row.linked && row.url !== null) return drawLinked(el, `${at}:${n}`, cell, row.url, browse)

            return (
              <Text key={`${at}:${n}`} color={cell?.color} wrap="truncate-end">
                {(cell?.text ?? '') || ' '}
              </Text>
            )
          })}
        </Box>
      ))}
    </Box>
  )
}

// The checks of the head, a failed one linked to its run.
export function drawChecks(el: Elements, entry: Entry | undefined, browse: Browse | null) {
  const { Text } = el
  if (entry?.ready == null) return <Text dimColor>{entry?.error ?? '…'}</Text>
  const rows = checkRows(entry.ready)
  if (rows.length === 0) return <Text dimColor>no checks</Text>

  return drawTable(el, rows, browse, { at: 'check', shrink: 1 })
}

// The findings of the pull request and how they were handled, each linked
// to where it was raised. When a later read failed, its error shows above
// what was read before, so that does not pass for the current state.
export function drawFindings(el: Elements, entry: Entry | undefined, browse: Browse | null) {
  const { Box, Text } = el
  const failed = entry?.reportError ?? null
  if (entry?.report == null && failed === null) return <Text dimColor>…</Text>
  // Without a report, the open review threads still show, under its error.
  const rows = findingRows(entry?.report ?? null, entry?.ready?.open_threads)
  const error = failed === null ? null : <Text color="error">{failed}</Text>

  return (
    <Box flexDirection="column">
      {error}
      {rows.length > 0 && drawTable(el, rows, browse, { at: 'finding', shrink: 3, note: 4 })}
      {rows.length === 0 && entry?.report != null && <Text dimColor>no findings</Text>}
    </Box>
  )
}
