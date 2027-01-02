'use strict'
// A stand-in for the API of VS Code, as far as the extension uses it.

const Module = require('node:module')

const calls = []
const settings = {}
const note = name => (...args) => { calls.push([name, ...args]) }
const disposable = { dispose() {} }
const commands = {}
const panels = []

/** A view or tab with a page; \`sent\` holds the states it was sent. */
function surface() {
  const sent = []
  let receive
  return {
    visible: true,
    sent,
    last: () => sent.at(-1),
    press: message => receive(message),
    reveal: note('reveal'),
    onDidDispose: () => disposable,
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
    createOutputChannel: () => ({ appendLine() {}, ...disposable }),
    createStatusBarItem: () => { vscode.status = { show() { this.shown = true }, hide() { this.shown = false }, ...disposable }; return vscode.status },
    createWebviewPanel: () => { panels.push(surface()); return panels.at(-1) },
    registerWebviewViewProvider: (_, provider) => { vscode.provider = provider; return disposable },
    setStatusBarMessage: note('message'),
    showInformationMessage: note('info'),
    showTextDocument: note('document'),
  },
  workspace: {
    workspaceFolders: [],
    getConfiguration: () => ({ get: name => settings[name] }),
    onDidChangeWorkspaceFolders: () => disposable,
  },
}

const load = Module._load
Module._load = (name, ...more) => (name === 'vscode' ? vscode : load(name, ...more))

/** What the extension is given when it starts; \`memory\` outlasts a reload. */
function context(dir, memory = new Map()) {
  return {
    subscriptions: [],
    extensionUri: uri('/extension'),
    globalStorageUri: uri(dir),
    workspaceState: { get: (key, other) => structuredClone(memory.get(key)) ?? other, update: async (key, value) => { memory.set(key, structuredClone(value)) } },
  }
}

module.exports = { calls, commands, context, panels, settings, surface, vscode }
