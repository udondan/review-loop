// A pull request as rlp takes it: its URL, owner/repo#123 or
// github:owner/repo#123. Each is turned into owner/repo#123.
const PR =
  /https:\/\/github\.com\/([\w.-]+\/[\w.-]+)\/pull\/(\d+)|(?:github:)?([\w.-]+\/[\w.-]+)#(\d+)/

export function prOf(text: string): string | null {
  const found = text.match(PR)
  if (!found) return null

  return found[1] ? `${found[1]}#${found[2]}` : `${found[3]}#${found[4]}`
}

// A call of rlp in a shell command: as a word at the start or after a pipe,
// `&&`, `;` or a path.
const RLP = /(?:^|[\s;&|(/])rlp\s/g

// A quoted argument that is just a pull request.
const QUOTED_PR = new RegExp(`^(?:${PR.source})$`)

// The pull request the last call of rlp in a shell command names, leaving
// out quoted text such as a reason unless it is just a pull request: null if
// it names none, undefined if it runs no rlp.
export function commandPr(command: string): string | null | undefined {
  // Quoted text is an argument, never a command: drop it before looking for
  // calls, but keep a quoted pull request.
  const bare = command.replace(
    /"((?:[^"\\]|\\.)*)"|'([^']*)'/g,
    (_, double?: string, single?: string) => {
      const inner = double ?? single ?? ''

      return QUOTED_PR.test(inner) ? inner : ''
    },
  )
  const calls = [...bare.matchAll(RLP)]
  const last = calls.at(-1)
  if (last === undefined) return undefined
  const call = bare.slice(last.index + last[0].indexOf('rlp')).split(/&&|\|\||[;|\n]/)[0] ?? ''

  return prOf(call)
}

// The pull request a tool call of rlp names: from the command of Bash or of
// Monitor, where a watch often runs, or the `pr` of an MCP tool of rlp. null
// if it names none, undefined if it calls no rlp.
export function toolPr(e: { tool: string; command?: unknown; pr?: unknown }): string | null | undefined {
  if (e.tool === 'Bash' || e.tool === 'Monitor') {
    return typeof e.command === 'string' ? commandPr(e.command) : undefined
  }
  if (e.tool.startsWith('mcp__') && /rlp_/.test(e.tool)) {
    return typeof e.pr === 'string' ? prOf(e.pr) : null
  }

  return undefined
}

// A pull request's page on GitHub.
export function url(pr: string): string {
  const [repo, number] = pr.split('#')

  return `https://github.com/${repo}/pull/${number}`
}

// How the band names a pull request: by its number alone when it belongs to
// a remote of the checkout, else with its repository.
export function short(pr: string, repos: string[]): string {
  const [repo, number] = pr.split('#')

  return repos.includes(repo?.toLowerCase() ?? '') ? `#${number}` : pr
}
