'use strict'
// Opens what rlp names: pages, files, worktrees and agent sessions.

const vscode = require('vscode')

const browse = url => vscode.env.openExternal(vscode.Uri.parse(url))

async function terminalOf(pids) {
  for (const terminal of vscode.window.terminals) if (pids.includes(await terminal.processId)) return terminal
  return null
}

/** Shows a session: its chat, or the terminal it runs in. */
async function openSession({ id, cwd, place, pids }) {
  // Without a place, it is a chat of this window.
  if (place === null || place === 'not running') {
    const query = `session=${encodeURIComponent(id)}`
    return vscode.env.openExternal(vscode.Uri.from({ scheme: vscode.env.uriScheme, authority: 'anthropic.claude-code', path: '/open', query }))
  }
  const terminal = place === 'terminal' ? await terminalOf(pids) : null
  if (terminal) return terminal.show()
  // Opening a chat of another window here would start the session a second time.
  return vscode.window.showInformationMessage(`This session (${place}) works in ${cwd}`)
}

const OPENS = {
  page: ({ url }) => browse(url),
  file: ({ path, line }) => {
    const at = Math.max(0, line - 1)
    return vscode.window.showTextDocument(vscode.Uri.file(path), { selection: new vscode.Range(at, 0, at, 0) })
  },
  tree: ({ path }) => vscode.commands.executeCommand('vscode.openFolder', vscode.Uri.file(path), { forceNewWindow: true }),
  session: openSession,
  sample: () => vscode.window.setStatusBarMessage('Sample data: there is nothing to open', 3_000),
}

const open = async what => OPENS[what.what]?.(what)

module.exports = { open }
