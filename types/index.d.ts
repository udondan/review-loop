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
  can_request: boolean
  review?: Review
}

/** What `rlp --json bots` prints. */
export type BotList = {
  source: 'local' | 'user' | 'repo' | 'default'
  file?: string
  bots: Bot[]
  warning?: string
}

/** A check that did not pass, as `rlp --json ready` prints it. */
export type Check = { name: string; state: 'pending' | 'success' | 'failure'; url?: string | null }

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
export type Thread = { bot?: string | null }

/** What `rlp --json ready <pr>` prints, as far as the plugin reads it. */
export type Readiness = {
  ready: boolean
  bots: ReadyBot[]
  open_threads: Thread[]
  checks: Check[]
  passed?: Check[]
  conflict: boolean
  behind: boolean
  closed: boolean
  /** The file rlp moves on whenever it keeps or forgets a part of the pull request. */
  stamp?: string
}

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
}

/**
 * What the band and the pane show: the open pull requests the session's calls
 * of rlp named, in the order they were first named; the pull request of the
 * checkout, used while no call named one; the bots of each; the bots without
 * a pull request; the pull request the pane shows; why the last switch failed;
 * the repositories of the checkout's remotes, lowercased owner/repo; the bot
 * a press is switching right now.
 */
export type View = {
  named: string[]
  checkout: string | null
  repos: string[]
  entries: Record<string, Entry>
  plain: Entry
  selected: string | null
  failed: string | null
  busy: string | null
  /** Whether the pane lists the bots that are off. */
  offOpen: boolean
}

declare module 'claude-code' {
  interface PluginState {
    'review-loop': { view: Shaped<View> }
  }
}
