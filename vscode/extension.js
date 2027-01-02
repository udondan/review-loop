'use strict'
const vscode = require('vscode')
const { Overview } = require('./lib/overview')
const { attach } = require('./lib/page')
const { Requests } = require('./lib/requests')

// How often it looks whether rlp changed what it keeps of a pull request: a
// look at the time of a file, which asks neither rlp nor GitHub.
const TICK_MS = 1_500

function activate(context) {
  const output = vscode.window.createOutputChannel('Review loop')
  const view = new Overview(line => output.appendLine(`${new Date().toLocaleTimeString()} ${line}`), context)
  const command = (name, run) => vscode.commands.registerCommand(`reviewLoop.${name}`, run)
  let tab
  const openTab = () => {
    if (tab) return tab.reveal()
    tab = vscode.window.createWebviewPanel('reviewLoop.tab', 'Review loop', vscode.ViewColumn.Active, {})
    tab.iconPath = vscode.Uri.joinPath(context.extensionUri, 'media', 'tab.svg')
    attach(view, tab, context.extensionUri)
    tab.onDidDispose(() => { tab = undefined })
  }
  // Where the overview is open in a tab already, it stays there.
  const show = async (pr, taken) => {
    const found = pr === null ? null : await view.find(pr)
    // Left alone, or given up meanwhile: the plugin shows its own pane.
    if ((pr !== null && found === null) || !taken()) return
    if (found !== null) view.show(found)
    if (tab) tab.reveal()
    else void vscode.commands.executeCommand('reviewLoop.prs.focus')
  }
  const timer = setInterval(() => void view.tick(), TICK_MS)
  context.subscriptions.push(
    output,
    view,
    new Requests(show, { log: view.log }),
    { dispose: () => clearInterval(timer) },
    vscode.window.registerWebviewViewProvider('reviewLoop.prs', { resolveWebviewView: surface => attach(view, surface, context.extensionUri) }),
    vscode.workspace.onDidChangeWorkspaceFolders(() => { view.localAt = 0 }),
    command('sample', () => view.toggleSample()),
    command('refresh', () => view.refresh()),
    command('openTab', openTab),
  )
  void view.tick()
}

module.exports = { activate }
