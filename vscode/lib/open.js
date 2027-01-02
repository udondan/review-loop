'use strict'
// Opens what a card names: pages, files, worktrees and agent sessions.

const fs = require('node:fs')
const path = require('node:path')
const vscode = require('vscode')
const { inside } = require('./window')

async function browse(url) {
  if (url && /^https:\/\//.test(url)) await vscode.env.openExternal(vscode.Uri.parse(url))
}

const openPage = pr => browse(`https://github.com/${pr.replace('#', '/pull/')}`)

/** The processes above `pid`, itself included. */
function above(pid, parents) {
  const all = new Set()
  for (let one = pid; one > 1 && !all.has(one); one = parents.get(one) ?? 0) all.add(one)
  return all
}

/**
 * Where a session runs, in a word, or null for a chat of this window: its
 * extension host, this process, started it.
 */
function whereIs(session, parents) {
  if (session.agent !== 'claude') return session.agent
  if (session.pid === undefined) return 'not running'
  if (parents.get(session.pid) === process.pid) return null
  return session.entry === 'cli' ? 'terminal' : 'other window'
}

async function terminalOf(session, parents) {
  const pids = above(session.pid, parents)
  for (const terminal of vscode.window.terminals) if (pids.has(await terminal.processId)) return terminal
  return null
}

/** Shows a session: its chat, or the terminal it runs in. */
async function openSession(session, parents) {
  const where = whereIs(session, parents)
  if (where === null || where === 'not running') {
    const query = `session=${encodeURIComponent(session.id)}`
    const uri = vscode.Uri.from({ scheme: vscode.env.uriScheme, authority: 'anthropic.claude-code', path: '/open', query })
    return vscode.env.openExternal(uri)
  }
  const terminal = where === 'terminal' ? await terminalOf(session, parents) : null
  if (terminal) return terminal.show()
  // Opening a chat of another window here would start the session a second time.
  return vscode.window.showInformationMessage(`This session (${where}) works in ${session.cwd}`)
}

const openTree = tree => vscode.commands.executeCommand('vscode.openFolder', vscode.Uri.file(tree), { forceNewWindow: true })

/** A finding opens in its worktree, anything else on its page. */
async function openRow({ path: name, line, url }, tree) {
  const file = name && tree ? path.resolve(tree, name) : null
  if (file === null || !inside(tree, file) || !fs.existsSync(file)) return browse(url)
  const at = Math.max(0, (line ?? 1) - 1)
  return vscode.window.showTextDocument(vscode.Uri.file(file), { selection: new vscode.Range(at, 0, at, 0) })
}

module.exports = { browse, openPage, openRow, openSession, openTree, whereIs }
