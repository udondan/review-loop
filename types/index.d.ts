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

/**
 * What the pane shows: the pull request, the one the last call of rlp named,
 * the last list, why it could not be read, and why the last switch failed.
 */
export type View = {
  pr: string | null
  named: string | null
  list: BotList | null
  error: string | null
  failed: string | null
}

declare module 'claude-code' {
  interface PluginState {
    'review-loop': { view: Shaped<View> }
  }
}
