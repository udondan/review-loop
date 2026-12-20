import type { Check, Entry, Open, Readiness, Recorded, Report, Tab, Thread, View } from '../types'

import type { Part } from './text'
import { VERSION } from './version'

/** A row of a tab: its cells, the page one links to, and which one. */
export type Row = { cells: Part[]; url: string | null; linked: number }

// How a check stands, by mark, word and color; the rank orders the rows so
// what keeps the pull request from being ready comes first.
function stand(check: Check): { mark: string; word: string; color: Part['color']; rank: number } {
  if (check.state === 'failure') return { mark: '✗', word: 'failed', color: 'error', rank: 0 }
  if (check.state === 'pending') return { mark: '⏳', word: 'running', color: 'warning', rank: 1 }
  if (check.skipped === true) return { mark: '–', word: 'skipped', color: 'subtle', rank: 3 }

  return { mark: '✓', word: 'passed', color: 'success', rank: 2 }
}

// The checks of the head: failed, running, passed, skipped. A failed check
// links to its run.
export function checkRows(ready: Readiness): Row[] {
  return [...ready.checks, ...(ready.passed ?? [])]
    .map(check => ({ check, ...stand(check) }))
    .sort((a, b) => a.rank - b.rank)
    .map(({ check, mark, word, color }) => ({
      cells: [{ text: mark, color }, { text: check.name, color }, { text: word, color }],
      url: check.state === 'failure' ? (check.url ?? null) : null,
      linked: 2,
    }))
}

// Where a finding is: its file and line, or the conversation.
function place(finding: Open | Recorded | Thread): string {
  if (finding.path == null) return 'conversation'

  return finding.line == null ? finding.path : `${finding.path}:${finding.line}`
}

// What happened to a recorded finding: its sign, its word and the commit,
// rule or reason.
function handled(entry: Recorded): Part[] {
  if (entry.kind === 'fixed') {
    return [{ text: '✓', color: 'success' }, { text: 'fixed', color: 'success' }, { text: (entry.fixed_sha ?? '').slice(0, 7), color: 'subtle' }]
  }
  const note = entry.rule === undefined ? (entry.reason ?? '') : `rule ${entry.rule}`

  return [{ text: '–', color: 'subtle' }, { text: 'rejected', color: 'subtle' }, { text: note, color: 'subtle' }]
}

// The findings of the pull request: the open ones first, then the review
// threads still open that rlp does not report among them, such as one a
// person opened, then the recorded ones as they were recorded, each linked
// by its place to where it was raised. A finding that came back counts its
// repeats instead of a row of each.
export function findingRows(report: Report | null, threads: Thread[] = []): Row[] {
  const entries = report?.entries ?? []
  const ids = new Set(entries.map(entry => entry.id))
  const repeats = new Map<string, number>()
  for (const entry of entries) {
    if (entry.same_as != null && ids.has(entry.same_as)) {
      repeats.set(entry.same_as, (repeats.get(entry.same_as) ?? 0) + 1)
    }
  }
  const recorded = entries
    .filter(entry => entry.same_as == null || !ids.has(entry.same_as))
    .map(entry => {
      const times = repeats.get(entry.id) ?? 0
      const [mark, word, note] = handled(entry) as [Part, Part, Part]
      const text = [note.text, times > 0 ? `came back ${times}×` : ''].filter(t => t !== '').join(' · ')

      return { cells: [mark, word, { text: entry.bot ?? '?' }, { text: place(entry) }, { ...note, text }], url: entry.url, linked: 3 }
    })

  return [...openRows(report, threads), ...recorded]
}

// The open findings of rlp's report, and the open review threads it does
// not report; without a report, the threads alone.
function openRows(report: Report | null, threads: Thread[]): Row[] {
  const found = report?.open ?? []
  const known = new Set(found.flatMap(finding => [finding.id, finding.url]))
  const others = threads.filter(thread => !known.has(String(thread.id)) && !known.has(thread.url ?? ''))
  const row = (who: string, finding: Open | Thread, url: string | null) => ({
    cells: [{ text: '●', color: 'error' as const }, { text: 'open', color: 'error' as const }, { text: who }, { text: place(finding) }],
    url,
    linked: 3,
  })

  return [
    ...found.map(finding => row(finding.bot ?? '?', finding, finding.url)),
    ...others.map(thread => row(thread.bot ?? thread.author ?? '?', thread, thread.url ?? null)),
  ]
}

// How many findings and review threads of a pull request are open.
export function openCount(entry: Entry | undefined): number {
  return openRows(entry?.report ?? null, entry?.ready?.open_threads ?? []).length
}

// The tab the pane opens on until the user chose one: the one that shows
// what keeps the pull request from being ready, or what was found in one
// that `ended`.
export function tabOf(v: View, entry: Entry | undefined, ended: boolean): Tab {
  if (v.tab !== null) return v.tab
  if (ended) return 'findings'
  const ready = entry?.ready
  if (ready?.checks.some(check => check.state === 'failure') === true) return 'checks'
  if (openCount(entry) > 0) return 'findings'

  return 'bots'
}

// A version without what a build adds after x.y.z.
function core(version: string): string {
  return /^\d+\.\d+\.\d+/.exec(version)?.[0] ?? version
}

// The versions of the plugin and of rlp: red when they differ, or when rlp
// does not tell its own.
export function versions(cli: View['cli']): Part {
  if (cli === null) return { text: `plugin ${VERSION} · rlp …`, color: 'subtle' }
  const text = `plugin ${VERSION} · rlp ${cli.version ?? '?'}`
  const same = cli.version !== null && core(cli.version) === core(VERSION)

  return { text, color: same ? 'subtle' : 'error' }
}
