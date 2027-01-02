'use strict'
// Reads pull requests with rlp: at most four pull requests at once, and again as soon as any rlp command changed what it keeps of one.

const fs = require('node:fs')
const { run } = require('./discover')
const { limitOf } = require('./text')

const FRESH_S = 120
// Ten years: takes whatever rlp keeps.
const ANY_S = 315_360_000
const LIMIT_MS = 60_000
const AT_ONCE = 4
// A readiness this young counts for the details read after it.
const JUST_MS = 30_000

const stampOf = file => fs.promises.stat(file).then(s => s.mtimeMs, () => 0)

class Reader {
  /** `rlp`: gives the program; `changed`: called after each part read; `idle`: once nothing is left to read; `log`: takes a line. */
  constructor({ rlp, changed, idle = () => {}, cache = null, log = () => {}, exec = run }) {
    Object.assign(this, { rlp, changed, idle, cache, log, exec })
    this.entries = new Map()
    this.jobs = new Map()
    this.running = new Set()
    this.stamps = new Map()
    this.limited = null
  }

  isLimited() { return this.limited !== null && Date.now() < this.limited }

  /** Why nothing is read right now, if so. */
  paused() {
    if (!this.isLimited()) return null
    return `GitHub API limit reached, reading again at ${new Date(this.limited).toLocaleTimeString()}`
  }

  /** Asks for a read; one that waits already takes the wish on. */
  want(pr, cwd, { detail = false, maxAge = ANY_S } = {}) {
    if (this.isLimited()) return
    const old = this.jobs.get(pr)
    this.jobs.set(pr, { cwd, detail: detail || (old?.detail ?? false), maxAge: Math.min(maxAge, old?.maxAge ?? ANY_S) })
    this.pump()
  }

  /** Starts the reads that wait; at a rate limit, they wait for its reset. */
  pump() {
    if (this.isLimited()) return
    for (const [pr, job] of this.jobs) {
      if (this.running.size >= AT_ONCE) return
      if (this.running.has(pr)) continue
      this.jobs.delete(pr)
      this.running.add(pr)
      void this.read(pr, job).catch(e => this.log(`${pr}: ${e}`)).finally(() => {
        this.running.delete(pr)
        this.pump()
        if (this.running.size === 0) this.idle()
      })
    }
  }

  async json(pr, command, { cwd, maxAge }, ok) {
    const started = Date.now()
    const got = await this.exec(this.rlp(), ['--json', command, pr, '--max-age', String(maxAge)], cwd, 60_000)
    this.log(`rlp ${command} ${pr} --max-age ${maxAge}: ${got.code} in ${Date.now() - started} ms`)
    const lines = got.stderr.split('\n').map(l => l.trim()).filter(Boolean)
    const error = lines.find(l => /^(?:error|rlp):/i.test(l)) ?? lines.at(-1) ?? `rlp exited with ${got.code}`
    const limit = limitOf(error)
    if (limit !== null && !ok.includes(got.code)) this.limited = Math.max(limit, Date.now() + LIMIT_MS)
    if (ok.includes(got.code)) {
      try { return { value: JSON.parse(got.stdout), error: null, limited: false } } catch { /* told below */ }
    }
    return { value: null, error, limited: limit !== null }
  }

  put(pr, part) {
    this.entries.set(pr, { ...this.entries.get(pr), ...part })
    this.changed()
  }

  /** Whether a pull request is read right now or waits for it. */
  busy(pr) { return this.running.has(pr) || this.jobs.has(pr) }

  /** Takes what the cache has of a pull request not read yet. */
  recall(pr) {
    const kept = this.entries.has(pr) ? undefined : this.cache?.get(pr)
    if (kept) this.entries.set(pr, kept)
  }

  async read(pr, job) {
    const known = this.entries.get(pr)
    const just = known?.ready && !known.old && job.maxAge > FRESH_S && Date.now() - known.checked < JUST_MS
    // Right after a readiness, the details alone are missing.
    if (!(job.detail && just && known.report === undefined)) {
      const ready = await this.json(pr, 'ready', job, [0, 1])
      // At a rate limit, what was known stays.
      if (ready.limited) return this.changed()
      const now = Date.now()
      this.put(pr, { ready: ready.value, error: ready.error, checked: now, old: false, ...(job.maxAge <= FRESH_S ? { fresh: now } : {}) })
      if (ready.value === null) return
    }
    if (job.detail) {
      await Promise.all([
        this.json(pr, 'report', job, [0]).then(got => got.limited || this.put(pr, { report: got.value ?? this.entries.get(pr)?.report, reportError: got.error })),
        this.json(pr, 'bots', job, [0]).then(got => got.limited || this.put(pr, { list: got.value ?? this.entries.get(pr)?.list, listError: got.error })),
      ])
    }
    const entry = this.entries.get(pr)
    this.cache?.put(pr, entry)
    // The reads moved the stamp themselves: that is no change to read again.
    const file = entry.ready?.stamp
    if (file) this.stamps.set(file, await stampOf(file))
  }

  /** The pull requests whose stamp file changed since the last look. */
  async stamped(prs) {
    const changed = await Promise.all(prs.map(async pr => {
      const file = this.entries.get(pr)?.ready?.stamp
      // A read of this window moves the stamp too, and looks at it at the end.
      if (file === undefined || this.running.has(pr)) return false
      const time = await stampOf(file)
      const before = this.stamps.get(file)
      this.stamps.set(file, time)
      return before !== time
    }))
    return prs.filter((_, i) => changed[i])
  }

  /** Forgets the pull requests the window no longer has. */
  keep(prs) {
    for (const pr of this.entries.keys()) if (!prs.includes(pr)) this.entries.delete(pr)
  }
}

module.exports = { Reader, FRESH_S }
