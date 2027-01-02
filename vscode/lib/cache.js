'use strict'
// What was read of each pull request, in files that all windows share, so a
// reload shows it at once. Only the user can read them: they may come from a
// private repository.

const fs = require('node:fs')
const path = require('node:path')
const { isFinal } = require('./details')

const KEEP_MS = 30 * 24 * 3_600_000
const V = 1

class Cache {
  constructor(dir, log = () => {}) {
    Object.assign(this, { dir, log })
    fs.mkdirSync(dir, { recursive: true, mode: 0o700 })
  }

  file(pr) { return path.join(this.dir, `${encodeURIComponent(pr.toLowerCase())}.json`) }

  /** What was kept of a pull request, marked as old unless it is final, or undefined. */
  get(pr) {
    try {
      const { v, entry } = JSON.parse(fs.readFileSync(this.file(pr), 'utf8'))
      return v === V && entry?.ready ? { ...entry, old: !isFinal(entry) } : undefined
    } catch { return undefined }
  }

  put(pr, { ready, report, list }) {
    if (!ready) return
    const file = this.file(pr)
    const part = `${file}.${process.pid}`
    try {
      // Moved into place, so another window never reads half a file.
      fs.writeFileSync(part, JSON.stringify({ v: V, entry: { ready, report, list } }), { mode: 0o600 })
      fs.renameSync(part, file)
    } catch (error) { this.log(`can't keep ${pr}: ${error.message}`) }
  }

  sweep(now = Date.now()) {
    for (const name of fs.readdirSync(this.dir)) {
      const file = path.join(this.dir, name)
      try { if (now - fs.statSync(file).mtimeMs > KEEP_MS) fs.rmSync(file) } catch { /* another window was faster */ }
    }
  }
}

module.exports = { Cache }
