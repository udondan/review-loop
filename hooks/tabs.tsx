import type { EngineInterface } from 'claude-code'

import type { Entry, Tab } from '../types'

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
export function drawTabs(el: Elements, entry: Entry | undefined, shown: Tab, choose: (tab: Tab) => unknown) {
  const { Box, Button } = el
  const label = names(entry)

  return (
    <Box flexDirection="row" gap={1} marginTop={1}>
      {(['checks', 'findings', 'bots'] as const).map(tab => (
        <Button
          key={`tab:${tab}`}
          label={label[tab]}
          variant={tab === shown ? 'primary' : 'secondary'}
          dimColor={tab !== shown}
          onPress={() => choose(tab)}
        />
      ))}
    </Box>
  )
}

// Rows in columns, a Box per column: off the terminal the text is
// proportional, and spaces would line nothing up. The first column holds
// the signs, centered; a row with a page links one cell to it; the last
// column takes the room that is left and cuts what does not fit, or VS Code
// would wrap the whole column below the others.
// The column at `shrink` holds the long texts: it shrinks and cuts them
// when the pane is narrow, so the others, such as a link, keep their place.
function drawTable(el: Elements, rows: Row[], at: string, shrink?: number) {
  const { Box, Text, Link } = el
  const count = Math.max(0, ...rows.map(row => row.cells.length))
  const cut = shrink ?? count - 1

  return (
    <Box flexDirection="row" gap={2} marginTop={1}>
      {[...Array(count).keys()].map(i => (
        <Box
          key={`${at}:col:${i}`}
          flexDirection="column"
          alignItems={i === 0 ? 'center' : undefined}
          flexShrink={i === cut ? 1 : 0}
          flexGrow={i === count - 1 ? 1 : 0}
          minWidth={i === cut ? 0 : undefined}
          overflow={i === cut ? 'hidden' : undefined}
        >
          {rows.map((row, n) => {
            const cell = row.cells[i]
            const linked = i === row.linked && row.url !== null

            return (
              <Text key={`${at}:${n}`} color={cell?.color} wrap="truncate-end">
                {linked ? <Link href={row.url ?? ''}>{cell?.text ?? ''}</Link> : (cell?.text ?? '') || ' '}
              </Text>
            )
          })}
        </Box>
      ))}
    </Box>
  )
}

// The checks of the head, a failed one linked to its run.
export function drawChecks(el: Elements, entry: Entry | undefined) {
  const { Text } = el
  if (entry?.ready == null) return <Text dimColor>{entry?.error ?? '…'}</Text>
  const rows = checkRows(entry.ready)
  if (rows.length === 0) return <Text dimColor>no checks</Text>

  return drawTable(el, rows, 'check', 1)
}

// The findings of the pull request and how they were handled, each linked
// to where it was raised. When a later read failed, its error shows above
// what was read before, so that does not pass for the current state.
export function drawFindings(el: Elements, entry: Entry | undefined) {
  const { Box, Text } = el
  const failed = entry?.reportError ?? null
  if (entry?.report == null && failed === null) return <Text dimColor>…</Text>
  // Without a report, the open review threads still show, under its error.
  const rows = findingRows(entry?.report ?? null, entry?.ready?.open_threads)
  const error = failed === null ? null : <Text color="error">{failed}</Text>

  return (
    <Box flexDirection="column">
      {error}
      {rows.length > 0 && drawTable(el, rows, 'finding')}
      {rows.length === 0 && entry?.report != null && <Text dimColor>no findings</Text>}
    </Box>
  )
}
