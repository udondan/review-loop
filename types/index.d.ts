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

/** What `rlp --json ready <pr>` prints, as far as the plugin reads it. */
export type Readiness = {
  ready: boolean
  open_threads: unknown[]
  checks: Check[]
  conflict: boolean
  behind: boolean
  closed: boolean
}

/**
 * The bots of one pull request, whether it is ready, and why the bots could
 * not be read last time.
 */
export type Entry = {
  list: BotList | null
  ready: Readiness | null
  error: string | null
}

/**
 * What the band and the pane show: the open pull requests the session's calls
 * of rlp named, in the order they were first named; the pull request of the
 * checkout, used while no call named one; the bots of each; the bots without
 * a pull request; the pull request the pane shows; why the last switch failed.
 */
export type View = {
  named: string[]
  checkout: string | null
  entries: Record<string, Entry>
  plain: Entry
  selected: string | null
  failed: string | null
}

declare module 'claude-code' {
  interface PluginState {
    'review-loop': { view: Shaped<View> }
  }
}
