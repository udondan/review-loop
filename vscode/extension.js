'use strict'
const vscode = require('vscode')
const { Overview } = require('./lib/overview')
const { attach } = require('./lib/page')
const { Requests } = require('./lib/requests')

function activate(context) {
  const output = vscode.window.createOutputChannel('Review loop')
  const log = line => output.appendLine(`${new Date().toLocaleTimeString()} ${line}`)
  const view = new Overview(log, context)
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
    if (found !== null) view.say({ do: 'show', pr: found })
    if (tab) tab.reveal()
    else void vscode.commands.executeCommand('reviewLoop.prs.focus')
  }
  context.subscriptions.push(
    output,
    view,
    new Requests(show, { log }),
    vscode.window.registerWebviewViewProvider('reviewLoop.prs', { resolveWebviewView: surface => attach(view, surface, context.extensionUri) }),
    vscode.window.onDidChangeWindowState(() => view.look()),
    vscode.workspace.onDidChangeWorkspaceFolders(() => view.tellWindow()),
    vscode.workspace.onDidChangeConfiguration(change => view.configure(change)),
    command('sample', () => view.say({ do: 'sample' })),
    command('refresh', () => view.say({ do: 'refresh' })),
    command('openTab', openTab),
  )
}

module.exports = { activate }
