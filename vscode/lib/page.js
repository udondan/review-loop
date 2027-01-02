'use strict'
// The page of the overview, in a view of the sidebar or in an editor tab, and
// what its buttons do.

const { randomBytes } = require('node:crypto')
const vscode = require('vscode')
const { isEnded } = require('./ended')
const { browse, openPage, openRow, openSession, openTree } = require('./open')

const SCRIPTS = ['parts.js', 'card.js', 'details.js', 'view.js']

// What opens something of a card: nothing of the sample data can.
const OPENS = {
  pr: (view, card) => openPage(card.pr),
  check: (view, card, { i }) => openDetail(view, card, 'checks', i),
  finding: (view, card, { i }) => openDetail(view, card, 'findings', i),
  page: (view, card, { i }) => browse(detail(view, card, 'findings', i)?.url),
  session: (view, card, { i }) => card.sessions[i] && openSession(card.sessions[i].session, view.parents),
  tree: (view, card, { i }) => card.trees[i] && openTree(card.trees[i].path),
}

const ACTIONS = {
  sample: view => view.toggleSample(),
  tab: (view, card, { tab }) => view.chooseTab(tab),
  switch: (view, card, { bot }) => view.bots.toggle(card?.pr ?? null, bot),
  reset: (view, card) => view.bots.reset(card?.pr ?? null),
  select: (view, card) => card && view.select(card.pr),
  remove: (view, card) => card && isEnded(card) && view.remove(card.pr),
}

function detail(view, card, section, i) {
  return card.pr === view.shownPr ? view.shownDetails?.[section].rows[i] : undefined
}

function openDetail(view, card, section, i) {
  const row = detail(view, card, section, i)
  return row && openRow(row, card.trees[0]?.path)
}

/** Does what the page asks for. It names a card and an index, never a path or a link. */
async function act(view, message) {
  const card = view.cards.find(c => c.pr === message.pr)
  if (message.pr != null && !card) return
  const action = Object.hasOwn(ACTIONS, message.do) ? ACTIONS[message.do] : undefined
  if (action) return action(view, card, message)
  if (!card || !Object.hasOwn(OPENS, message.do)) return
  if (view.sample) return void vscode.window.setStatusBarMessage('Sample data: there is nothing to open', 3_000)
  return OPENS[message.do](view, card, message)
}

/** Fills the webview of `surface` with the page and returns what the overview sends its state to. */
function attach(view, surface, home) {
  const { webview } = surface
  const media = vscode.Uri.joinPath(home, 'media')
  const nonce = randomBytes(16).toString('hex')
  const src = name => webview.asWebviewUri(vscode.Uri.joinPath(media, name))
  webview.options = { enableScripts: true, localResourceRoots: [media] }
  const entry = { webview, get visible() { return surface.visible }, sent: null }
  webview.onDidReceiveMessage(message => void (message.do === 'hello' ? view.send(entry) : act(view, message)))
  surface.onDidDispose(() => view.surfaces.delete(entry))
  view.surfaces.add(entry)
  const scripts = SCRIPTS.map(name => `<script nonce="${nonce}" src="${src(name)}"></script>`).join('')
  webview.html = `<!DOCTYPE html><html lang="en"><head><meta charset="utf-8">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src ${webview.cspSource}; script-src 'nonce-${nonce}'">
<link rel="stylesheet" href="${src('view.css')}"></head><body><div id="app"></div>${scripts}</body></html>`
}

module.exports = { act, attach }
