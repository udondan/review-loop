'use strict'
// Takes what the plugin of Claude Code asks the overview of this window to
// show. This window notes the ID of its process, which starts the sessions, in
// a folder; the plugin finds the note by it and writes a request beside it.

const fs = require('node:fs')
const os = require('node:os')
const path = require('node:path')

/** The folder; the plugin has the same one, in hooks/vscode.ts. */
const folder = (home = os.homedir()) => path.join(home, '.cache', 'review-loop', 'vscode')

const PR = /^[\w.-]+\/[\w.-]+#\d+$/

class Requests {
  /** `show`: takes the pull request to show, or null for none in particular. */
  constructor(show, { dir = folder(), pid = process.pid, log = () => {} } = {}) {
    Object.assign(this, { show, log })
    this.note = path.join(dir, `${pid}.json`)
    this.request = path.join(dir, `${pid}.open`)
    try {
      fs.mkdirSync(dir, { recursive: true, mode: 0o700 })
      fs.rmSync(this.request, { force: true })
      fs.writeFileSync(this.note, '{}\n', { mode: 0o600 })
      this.watcher = fs.watch(dir, () => this.take())
      this.watcher.on('error', error => log(`can't watch for requests: ${error.message}`))
    } catch (error) {
      // Without the note, the plugin shows its own pane.
      log(`can't take requests: ${error.message}`)
      this.dispose()
    }
  }

  take() {
    let text
    try {
      text = fs.readFileSync(this.request, 'utf8')
      // Empty while it is being written: the next change brings the rest.
      if (text === '') return
      // Gone tells the plugin that it was taken.
      fs.rmSync(this.request)
    } catch { return }
    try {
      const { pr } = JSON.parse(text)
      this.show(PR.test(pr) ? pr : null)
    } catch (error) { this.log(`can't read a request: ${error.message}`) }
  }

  dispose() {
    this.watcher?.close()
    fs.rmSync(this.note, { force: true })
  }
}

module.exports = { Requests, folder }
