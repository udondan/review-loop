'use strict'
// The page of the overview, in a view of the sidebar or in an editor tab.

const { randomBytes } = require('node:crypto')
const vscode = require('vscode')

const SCRIPTS = ['parts.js', 'card.js', 'details.js', 'view.js']
// What its buttons ask rlp for.
const ASKS = ['sample', 'tab', 'switch', 'reset', 'select', 'remove', 'pr', 'check', 'finding', 'page', 'session', 'tree']

/** Fills the webview of `surface` with the page and connects it with the overview. */
function attach(view, surface, home) {
  const { webview } = surface
  const media = vscode.Uri.joinPath(home, 'media')
  const nonce = randomBytes(16).toString('hex')
  const src = name => webview.asWebviewUri(vscode.Uri.joinPath(media, name))
  webview.options = { enableScripts: true, localResourceRoots: [media] }
  const entry = { webview, get visible() { return surface.visible } }
  webview.onDidReceiveMessage(message => {
    if (message.do === 'hello') { if (view.state) void webview.postMessage(view.state) }
    else if (ASKS.includes(message.do)) view.say(message)
  })
  // A view of the sidebar has the first, an editor tab the second.
  const changed = surface.onDidChangeVisibility ?? surface.onDidChangeViewState
  changed(() => view.look())
  surface.onDidDispose(() => view.remove(entry))
  view.add(entry)
  const scripts = SCRIPTS.map(name => `<script nonce="${nonce}" src="${src(name)}"></script>`).join('')
  webview.html = `<!DOCTYPE html><html lang="en"><head><meta charset="utf-8">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src ${webview.cspSource}; script-src 'nonce-${nonce}'">
<link rel="stylesheet" href="${src('view.css')}"></head><body><div id="app"></div>${scripts}</body></html>`
}

module.exports = { attach }
