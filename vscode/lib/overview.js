'use strict'
// The overview of this window: tells rlp what the window is and what the user
// does, and shows and opens what rlp says.

const fs = require('node:fs')
const path = require('node:path')
const vscode = require('vscode')
const { Core } = require('./core')
const { open } = require('./open')
const { Status } = require('./status')

const VERSION = require('../package.json').version
const setting = name => vscode.workspace.getConfiguration('reviewLoop').get(name)

/** What shows while rlp does not run. */
const down = why => ({
  cards: [], selected: null, details: null, tabs: null, tab: null, busy: null, failed: null, plain: null,
  versions: { text: `extension ${VERSION} · rlp ?`, differ: true },
  sample: false, totals: { failed: 0, waiting: 0, ready: 0, unknown: 0 }, found: false,
  paused: `rlp overview does not run: ${why}. It needs rlp ${VERSION} or newer.`,
})

/** The file for what the user chose in this window, or null without a workspace. */
function memoryOf({ storageUri, workspaceState, globalStorageUri }) {
  // Earlier versions kept what they read there.
  fs.rmSync(path.join(globalStorageUri.fsPath, 'pulls'), { recursive: true, force: true })
  if (!storageUri) return null
  const file = path.join(storageUri.fsPath, 'overview.json')
  if (!fs.existsSync(file)) {
    // And what the user chose in the state of the workspace.
    const kept = ['tab', 'ended', 'removed'].map(key => [key, workspaceState.get(key)]).filter(([, value]) => value != null)
    fs.mkdirSync(storageUri.fsPath, { recursive: true })
    fs.writeFileSync(file, JSON.stringify(Object.fromEntries(kept)), { mode: 0o600 })
  }
  return file
}

class Overview {
  constructor(log, context) {
    this.surfaces = new Set()
    this.state = null
    this.looking = false
    // Who waits for the answer to a `find`.
    this.finds = []
    this.status = new Status()
    let memory = null
    try { memory = memoryOf(context) } catch (error) { log(`can't keep what you choose: ${error.message}`) }
    this.core = new Core({
      log,
      // Not in the folder of the window: which one rlp works in, it is told.
      command: () => ({ program: setting('rlpPath') || 'rlp', args: ['overview', ...(memory ? ['--memory', memory] : [])], cwd: context.extensionUri.fsPath }),
      started: () => this.tellWindow(),
      told: message => this.take(message),
      failed: why => {
        this.answer(null)
        this.show(down(why))
      },
    })
    this.core.start()
  }

  // --- What rlp says ---

  take({ state, open: what, found, log }) {
    if (state) this.show(state)
    if (what) open(what).catch(error => void vscode.window.showErrorMessage(`Review loop can't open this: ${error.message}`))
    if (found) this.answer(found)
    if (log) this.core.log(log)
  }

  show(state) {
    this.state = state
    for (const surface of this.surfaces) void surface.webview.postMessage(state)
    this.status.draw(state)
  }

  /** Ends the searches for the pull request `found` answers, or all of them without one. */
  answer(found) {
    const ended = this.finds.filter(f => found === null || f.pr === found.pr)
    this.finds = this.finds.filter(f => !ended.includes(f))
    for (const { resolve } of ended) resolve(found?.name ?? null)
  }

  // --- What rlp is told ---

  tellWindow() {
    const folders = (vscode.workspace.workspaceFolders ?? []).filter(f => f.uri.scheme === 'file').map(f => f.uri.fsPath)
    this.say({ do: 'window', folders, keep_merged: String(setting('keepMerged') ?? ''), version: VERSION, pid: process.pid })
    this.say({ do: 'look', looking: this.looking })
  }

  say(message) { return this.core.say(message) }

  /** Tells whether the user has the overview in sight, if that changed. */
  look() {
    const looking = vscode.window.state.focused && [...this.surfaces].some(s => s.visible)
    if (looking === this.looking) return
    this.looking = looking
    this.say({ do: 'look', looking })
  }

  /** The name here of a pull request someone asks for, or null if the overview can't show it. */
  find(pr) {
    return new Promise(resolve => {
      if (this.say({ do: 'find', pr })) this.finds.push({ pr, resolve })
      else resolve(null)
    })
  }

  add(surface) {
    this.surfaces.add(surface)
    this.look()
  }

  remove(surface) {
    this.surfaces.delete(surface)
    this.look()
  }

  /** Takes changed settings. */
  configure(change) {
    if (change.affectsConfiguration('reviewLoop.rlpPath')) {
      this.answer(null)
      this.core.restart()
    } else if (change.affectsConfiguration('reviewLoop.keepMerged')) this.tellWindow()
  }

  dispose() {
    this.core.stop()
    this.answer(null)
    this.status.dispose()
  }
}

module.exports = { Overview }
