/** How a bot reviewed the pull request, as `rlp --json bots <pr>` prints it. */
export type Review = {
  state: string
  rounds: {
    clean: number
    findings: number
    quota: number
    error: number
    declined: number
    pending: number
  }
  findings: { total: number; open: number }
}

/** One bot of `rlp --json bots`. */
export type Bot = {
  bot: string
  active: 'on' | 'off' | 'auto'
  /** Whether a label of the pull request switches it. */
  label?: boolean
  can_request: boolean
  review?: Review
}

/** What `rlp --json bots` prints. */
export type BotList = {
  source: 'local' | 'user' | 'repo' | 'default'
  file?: string
  bots: Bot[]
  warning?: string
  /** Labels that switch nothing, and bots switched off that the pull request would wait for otherwise. */
  warnings?: string[]
}

/** A check of the head, as `rlp --json ready` prints it. */
export type Check = {
  name: string
  state: 'pending' | 'success' | 'failure'
  url?: string | null
  /** Whether it passed by being skipped. */
  skipped?: boolean
}

/** A bot the pull request waits for, as `rlp --json ready` prints it. */
export type ReadyBot = {
  bot: string
  ready: boolean
  waived: boolean
  state: string
  /** How many reviews of the head came out clean or with findings. */
  passes?: number
  /** How many it needs. */
  needed?: number
}

/** An open review thread, as `rlp --json ready` prints it. */
/** An open review thread: its first comment, and the bot that opened it, if one did. */
export type Thread = {
  id?: number
  bot?: string | null
  author?: string | null
  path?: string | null
  line?: number | null
  url?: string
}

/** What `rlp --json ready <pr>` prints, as far as the plugin reads it. */
export type Readiness = {
  ready: boolean
  /** The title of the pull request, on one line; missing while unknown and from an older rlp. */
  title?: string
  bots: ReadyBot[]
  open_threads: Thread[]
  checks: Check[]
  passed?: Check[]
  conflict: boolean
  behind: boolean
  /** Whether it is closed or merged. */
  closed: boolean
  /** Whether it is merged; missing from an older rlp. */
  merged?: boolean
  /** The file rlp moves on whenever it keeps or forgets a part of the pull request. */
  stamp?: string
}

/** A recorded finding, as `rlp --json report` prints it. */
export type Recorded = {
  id: string
  kind: 'fixed' | 'rejected'
  bot?: string | null
  path?: string | null
  line?: number | null
  url: string
  reason?: string | null
  fixed_sha?: string | null
  /** The finding this one repeats. */
  same_as?: string | null
  /** The rule that answered it. */
  rule?: string
}

/** A finding of a bot that nobody answered yet, as `rlp --json report` prints it. */
export type Open = {
  id: string
  bot?: string | null
  path?: string | null
  line?: number | null
  url: string
}

/** What `rlp --json report <pr>` prints, as far as the plugin reads it. */
export type Report = { entries: Recorded[]; open: Open[] }

/** A tab of the pane. */
export type Tab = 'checks' | 'findings' | 'bots'

/**
 * One pull request: whether it is ready and why that could not be read last
 * time, which the band shows; its bots and why they could not be read last
 * time, which the pane shows and reads only while it is open.
 */
export type Entry = {
  ready: Readiness | null
  error: string | null
  list: BotList | null
  listError: string | null
  /** Its findings and how they were handled, which the pane reads only while it is open. */
  report: Report | null
  reportError: string | null
}

/**
 * What the band and the pane show: the open pull requests the session's calls
 * of rlp named, in the order they were first named; the pull request of the
 * checkout, used while no call named one; the bots of each; the bots without
 * a pull request; the pull request the pane shows; why the last switch failed;
 * the repositories of the checkout's remotes, lowercased owner/repo; the bot
 * a press is switching right now; when GitHub's rate limit resets, in ms,
 * while it is used up.
 */
export type View = {
  named: string[]
  checkout: string | null
  /** The merged and closed pull requests still shown, each with the time in ms it was seen closed. */
  ended: Record<string, number>
  /** Those no longer shown, since they were removed or their time was over. */
  removed: string[]
  repos: string[]
  entries: Record<string, Entry>
  plain: Entry
  selected: string | null
  failed: string | null
  busy: string | null
  /** Whether the pane lists the bots that are off. */
  offOpen: boolean
  /** Whether the pane shows what the signs mean. */
  legendOpen: boolean
  /** The tab of the pane the user chose; null until they chose one. */
  tab: Tab | null
  /** The version of rlp, null if `rlp --version` failed; null until read. */
  cli: { version: string | null } | null
  limited: number | null
}

declare module 'claude-code' {
  interface PluginState {
    'review-loop': { view: Shaped<View> }
  }
}
