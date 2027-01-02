'use strict'
// The item in the status bar: how many pull requests stand how.

const vscode = require('vscode')

class Status {
  constructor() {
    this.item = vscode.window.createStatusBarItem('reviewLoop.status', vscode.StatusBarAlignment.Left, 0)
    this.item.name = 'Review loop'
    this.item.command = 'reviewLoop.prs.focus'
  }

  draw({ cards, totals: t, sample }) {
    if (cards.length === 0) return this.item.hide()
    const parts = [['error', t.failed + t.unknown], ['clock', t.waiting], ['pass', t.ready]].filter(([, n]) => n > 0)
    this.item.text = `$(git-pull-request) ${parts.map(([icon, n]) => `$(${icon}) ${n}`).join('  ')}`.trim()
    const unread = t.unknown > 0 ? `, ${t.unknown} could not be read` : ''
    this.item.tooltip = `Review loop${sample ? ' (sample data)' : ''}: ${t.failed} blocked, ${t.waiting} waiting, ${t.ready} ready${unread}`
    this.item.show()
  }

  dispose() { this.item.dispose() }
}

module.exports = { Status }
