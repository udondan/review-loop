'use strict'
// Which merged and closed pull requests the overview still shows.

const { keepOf } = require('./details')

const isEnded = row => row.state === 'merged' || row.state === 'closed'
const isOpen = row => !isEnded(row) && row.state !== 'loading' && row.state !== 'unknown'

class Ended {
  /** `memory`: keeps it for the next start; `setting`: tells how long they stay. */
  constructor(memory, setting) {
    Object.assign(this, { memory, setting })
    // When each was first seen ended, and those the user removed.
    this.since = { ...memory.get('ended', {}) }
    this.removed = new Set(memory.get('removed', []))
  }

  shows(row, now = Date.now()) {
    if (!isEnded(row)) return true
    return !this.removed.has(row.pr) && now - (this.since[row.pr] ?? now) < keepOf(this.setting())
  }

  /** Notes which ended; one that is open again may end anew. */
  note(rows, now = Date.now()) {
    const before = JSON.stringify(this.since)
    for (const row of rows) {
      if (isEnded(row)) this.since[row.pr] ??= now
      if (isOpen(row)) {
        delete this.since[row.pr]
        this.removed.delete(row.pr)
      }
    }
    if (JSON.stringify(this.since) !== before) this.keep()
  }

  remove(pr) {
    this.removed.add(pr)
    this.keep()
  }

  /** Shows one again that was removed. */
  restore(pr) {
    if (this.removed.delete(pr)) this.keep()
  }

  keep() {
    void this.memory.update('ended', this.since)
    void this.memory.update('removed', [...this.removed])
  }
}

module.exports = { Ended, isEnded }
