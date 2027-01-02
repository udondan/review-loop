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
  /**
   * `show`: takes the pull request to show, or null for none in particular, and
   * what to call once it will: it tells whether the plugin still waits.
   */
  constructor(show, { dir = folder(), pid = process.pid, log = () => {} } = {}) {
    Object.assign(this, { show, log })
    // The request in work.
    this.current = null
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
      if (text === '' || text === this.current) return
    } catch { return void (this.current = null) }
    // The file changes more than once; each request counts once.
    this.current = text
    this.answer(text).catch(error => this.log(`can't answer a request: ${error.message}`))
  }

  async answer(text) {
    const { pr } = JSON.parse(text)
    await this.show(PR.test(pr) ? pr : null, () => this.taken())
  }

  /** Removes the request, which tells the plugin that it was taken; false if the plugin gave up before. */
  taken() {
    this.current = null
    try {
      fs.rmSync(this.request)
      return true
    } catch { return false }
  }

  dispose() {
    this.watcher?.close()
    try { fs.rmSync(this.note, { force: true }) } catch { /* then there is none */ }
  }
}

module.exports = { Requests, folder }
