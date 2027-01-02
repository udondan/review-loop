'use strict'
// A stand-in for the API of VS Code, as far as the extension uses it.

const Module = require('node:module')

const calls = []
const settings = {}
const note = name => (...args) => { calls.push([name, ...args]) }
const disposable = { dispose() {} }
const commands = {}
const panels = []
// What the extension logged, and its listeners.
const lines = []
const on = {}

/** A view or tab with a page; \`sent\` holds the states it was sent. */
function surface() {
  const sent = []
  const closed = []
  const seen = []
  let receive
  return {
    visible: true,
    sent,
    last: () => sent.at(-1),
    press: message => receive(message),
    reveal: note('reveal'),
    onDidDispose: f => { closed.push(f); return disposable },
    close: () => { for (const f of closed) f() },
    // As of a view of the sidebar; `see` shows or hides it.
    onDidChangeVisibility: f => { seen.push(f); return disposable },
    see(visible) {
      this.visible = visible
      for (const f of seen) f()
    },
    webview: {
      cspSource: 'csp',
      asWebviewUri: uri => uri.path,
      onDidReceiveMessage: f => { receive = f },
      postMessage: state => { sent.push(structuredClone(state)) },
    },
  }
}

const uri = path => ({ path, fsPath: path, scheme: 'file' })
const vscode = {
  Uri: { file: uri, parse: text => ({ text }), from: parts => parts, joinPath: (base, ...more) => uri([base.path, ...more].join('/')) },
  Range: class { constructor(...at) { this.at = at } },
  StatusBarAlignment: { Left: 1 },
  ViewColumn: { Active: -1 },
  commands: {
    registerCommand: (name, run) => { commands[name] = run; return disposable },
    executeCommand: note('command'),
  },
  env: { uriScheme: 'vscode', openExternal: note('open') },
  window: {
    state: { focused: true },
    terminals: [],
    createOutputChannel: () => ({ appendLine: line => { lines.push(line) }, ...disposable }),
    onDidChangeWindowState: f => { on.focus = f; return disposable },
    createStatusBarItem: () => { vscode.status = { show() { this.shown = true }, hide() { this.shown = false }, ...disposable }; return vscode.status },
    createWebviewPanel: () => { panels.push(surface()); return panels.at(-1) },
    registerWebviewViewProvider: (_, provider) => { vscode.provider = provider; return disposable },
    setStatusBarMessage: note('message'),
    showInformationMessage: note('info'),
    showErrorMessage: note('error'),
    showTextDocument: note('document'),
  },
  workspace: {
    workspaceFolders: [],
    getConfiguration: () => ({ get: name => settings[name] }),
    onDidChangeWorkspaceFolders: f => { on.folders = f; return disposable },
    onDidChangeConfiguration: f => { on.settings = f; return disposable },
  },
}

const load = Module._load
Module._load = (name, ...more) => (name === 'vscode' ? vscode : load(name, ...more))

/** What the extension is given when it starts; \`memory\` outlasts a reload. */
function context(dir, memory = new Map()) {
  return {
    subscriptions: [],
    extensionUri: uri('/extension'),
    globalStorageUri: uri(`${dir}/global`),
    storageUri: uri(`${dir}/window`),
    workspaceState: { get: (key, other) => structuredClone(memory.get(key)) ?? other, update: async (key, value) => { memory.set(key, structuredClone(value)) } },
  }
}

module.exports = { calls, commands, context, lines, on, panels, settings, surface, vscode }
