import type { EngineInterface } from 'claude-code'

import type { Entry, Tab } from '../types'

import { checkRows, findingRows, openCount } from './rows'
import type { Row } from './rows'

type Elements = ReturnType<EngineInterface['ui']['resolve']>

// The names of the tabs, with what each holds that keeps the pull request
// from being ready.
function names(entry: Entry | undefined): Record<Tab, string> {
  const failed = entry?.ready?.checks.filter(check => check.state === 'failure').length ?? 0
  const open = openCount(entry)

  return {
    checks: failed > 0 ? `Checks (${failed} failed)` : 'Checks',
    findings: open > 0 ? `Findings (${open} open)` : 'Findings',
    bots: 'Bots',
  }
}

// A button per tab; the one shown stands out.
export function drawTabs(el: Elements, entry: Entry | undefined, shown: Tab, choose: (tab: Tab) => unknown) {
  const { Box, Text, Button } = el
  const label = names(entry)

  return (
    <Box flexDirection="row" gap={1} marginTop={1}>
      {(['checks', 'findings', 'bots'] as const).map(tab => (
        <Button key={`tab:${tab}`} plain label={tab} onPress={() => choose(tab)}>
          {tab === shown ? (
            <Text inverse bold>{` ${label[tab]} `}</Text>
          ) : (
            <Text dimColor>{` ${label[tab]} `}</Text>
          )}
        </Button>
      ))}
    </Box>
  )
}

// Rows in columns; a row with a page links one cell to it.
function drawTable(el: Elements, rows: Row[], at: string) {
  const { Box, Text, Link } = el
  const width = (i: number) => Math.max(0, ...rows.map(r => r.cells[i]?.text.length ?? 0))

  return (
    <Box flexDirection="column" marginTop={1}>
      {rows.map((row, n) => (
        <Box key={`${at}:${n}`} flexDirection="row">
          {row.cells.map((cell, i) => {
            const last = i === row.cells.length - 1
            // The padding stays outside the link.
            const pad = last ? '' : ' '.repeat(Math.max(0, width(i) - cell.text.length))
            const linked = i === row.linked && row.url !== null

            return (
              <Text key={`cell:${i}`} color={cell.color} wrap="truncate-end">
                {i === 0 ? '' : '  '}
                {linked ? <Link href={row.url ?? ''}>{cell.text}</Link> : cell.text}
                {pad}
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

  return drawTable(el, rows, 'check')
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
