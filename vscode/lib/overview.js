'use strict'
// The pull requests of a window: finds them, keeps them fresh, and tells the
// page and the status bar what to show.

const vscode = require('vscode')
const { Bots } = require('./bots')
const { Cache } = require('./cache')
const { TABS, details, tabOf, tabs } = require('./details')
const { run, readRepos, readWork } = require('./discover')
const { Ended } = require('./ended')
const { whereIs } = require('./open')
const { OpenLists } = require('./lists')
const { readAgain, readDetails, readNew, readOld } = require('./fresh')
const { Reader } = require('./read')
const sample = require('./sample')
const { cards, ordered, totals } = require('./state')
const { Status } = require('./status')
const { versions } = require('./text')
const { joined } = require('./window')

const VERSION = require('../package.json').version
// Worktrees and sessions are local files; the list of open pull requests is not.
const LOCAL_MS = 15_000
const OPEN_MS = 60_000
const setting = name => vscode.workspace.getConfiguration('reviewLoop').get(name)

class Overview {
  constructor(log, context) {
    this.log = log
    this.memory = context.workspaceState
    const cache = new Cache(vscode.Uri.joinPath(context.globalStorageUri, 'pulls').fsPath, log)
    cache.sweep()
    this.surfaces = new Set()
    this.repos = []
    this.rows = []
    this.cards = []
    this.parents = new Map()
    this.open = new OpenLists(this.memory, log)
    this.localAt = 0
    this.signature = ''
    this.drawn = null
    this.selected = null
    this.chosenTab = this.memory.get('tab', null)
    this.version = undefined
    this.sample = null
    this.ended = new Ended(this.memory, () => setting('keepMerged'))
    this.bots = new Bots(this)
    this.reader = new Reader({ rlp: () => this.rlp, changed: () => this.draw(), idle: () => readDetails(this.reader, this.rows), cache, log })
    this.status = new Status()
  }

  get rlp() { return setting('rlpPath') || 'rlp' }

  get looking() { return vscode.window.state.focused && [...this.surfaces].some(s => s.visible) }

  get entries() { return this.sample ? this.sample.entries : this.reader.entries }

  // --- What there is to show ---

  shown() {
    if (this.sample) return ordered(sample.rows, this.entries).filter(r => !this.sample.removed.has(r.pr))
    return ordered(this.rows, this.entries).filter(r => this.ended.shows(r))
  }

  /** What the page shows. It gets no session IDs: it names a card and an index. */
  state() {
    const rows = this.shown()
    const own = this.repos.length === 1 ? Object.values(this.repos[0].remotes) : []
    const short = this.sample ? pr => pr.startsWith(sample.REPO) : pr => own.includes(pr.split('#')[0].toLowerCase())
    this.cards = cards(rows, this.entries, { short, where: s => (this.sample ? null : whereIs(s, this.parents)) })
    return {
      ...this.chosen(),
      cards: this.cards.map(c => ({ ...c, sessions: c.sessions.map(({ session, ...s }) => s) })),
      busy: this.bots.busy,
      failed: this.bots.failed,
      plain: this.sample || rows.length > 0 || this.open.at === 0 ? null : this.bots.checkout(),
      versions: versions(VERSION, this.version),
      sample: this.sample !== null,
      totals: totals(rows),
      found: this.sample !== null || this.open.at > 0,
      paused: this.sample ? null : this.reader.paused(),
    }
  }

  /** The pull request whose details show. One always does, so the page keeps its shape: the one chosen, or the first. */
  chosen() {
    const card = this.cards.find(c => c.pr === this.selected) ?? this.cards[0]
    this.shownPr = card?.pr ?? null
    this.shownDetails = null
    if (!card) return { selected: null, details: null, tabs: null, tab: null }
    const entry = this.entries.get(card.pr)
    this.shownDetails = details(entry)
    return { selected: card.pr, details: this.shownDetails, tabs: tabs(entry), tab: tabOf(this.chosenTab, entry) }
  }

  /** Draws several changes at once. */
  draw() {
    this.drawn ??= setTimeout(() => {
      this.drawn = null
      if (!this.sample) this.ended.note(ordered(this.rows, this.entries))
      this.send()
    }, 100)
  }

  send(to) {
    const state = this.state()
    const text = JSON.stringify(state)
    for (const surface of to ? [to] : this.surfaces) {
      // An unchanged page is left alone, with its scroll position and hover.
      if (surface.sent === text && !to) continue
      surface.sent = text
      void surface.webview.postMessage(state)
    }
    this.status.draw(state)
  }

  // --- What the user does ---

  select(pr) {
    this.selected = pr
    this.bots.failed = null
    this.send()
  }

  /**
   * The name here of a pull request someone asks for from outside, whatever
   * its case, or null if the overview can't show it. One it doesn't know may
   * just have been named.
   */
  async find(pr) {
    const known = () => this.rows.find(r => r.pr.toLowerCase() === pr.toLowerCase())
    if (!known()) await this.discover(false)
    const row = known()
    if (!row) return null
    this.ended.restore(row.pr)
    return ordered([row], this.reader.entries).some(r => this.ended.shows(r)) ? row.pr : null
  }

  /** Shows a pull request that `find` found. */
  show(pr) {
    if (this.sample) this.toggleSample()
    this.select(pr)
  }

  chooseTab(tab) {
    if (!TABS.includes(tab)) return
    this.chosenTab = tab
    void this.memory.update('tab', tab)
    this.send()
  }

  remove(pr) {
    if (this.sample) this.sample.removed.add(pr)
    else this.ended.remove(pr)
    this.send()
  }

  toggleSample() {
    this.sample = this.sample ? null : { entries: new Map(sample.entries), removed: new Set() }
    this.select(null)
  }

  putSample(pr, part) {
    this.sample.entries.set(pr, { ...this.entries.get(pr), ...part })
    this.send()
  }

  async refresh() {
    if (this.sample) return
    await this.discover(true)
    for (const row of this.rows) this.reader.want(row.pr, row.cwd, { detail: true, maxAge: 0 })
  }

  // --- Reading ---

  /** Finds worktrees, sessions and pull requests; asks GitHub for the open ones only when `ask` or a worktree changed. */
  async discover(ask) {
    this.localAt = Date.now()
    const folders = (vscode.workspace.workspaceFolders ?? []).filter(f => f.uri.scheme === 'file').map(f => f.uri.fsPath)
    const [repos, { work, parents }] = await Promise.all([readRepos(folders), readWork(this.rlp)])
    Object.assign(this, { repos, parents })
    // What is known already shows before GitHub answers.
    this.settle(work)
    if (this.version === undefined || ask) void this.readVersion()
    if (this.shown().length === 0) void this.bots.readPlain()
    const signature = JSON.stringify(repos.map(r => [r.gitDir, r.trees, r.remotes]))
    if (!ask && signature === this.signature) return
    this.signature = signature
    await this.open.read(repos)
    this.settle(work)
  }

  async readVersion() {
    this.version = null
    const got = await run(this.rlp, ['--version'])
    this.version = got.code === 0 ? got.stdout.trim().split(/\s+/).at(-1) : null
    this.draw()
  }

  /** Takes the pull requests of the worktrees and sessions, and reads those not read yet. */
  settle(work) {
    this.open.fill(this.repos)
    // Of those nobody works on any more, only the open ones are read.
    this.rows = joined(this.repos, work).filter(r => r.open || r.live)
    this.reader.keep(this.rows.map(r => r.pr))
    readNew(this.reader, this.rows)
    this.draw()
  }

  /** Reads pull requests from what rlp keeps, after a part of them changed. */
  again(prs) { readAgain(this.reader, this.rows.filter(r => prs.includes(r.pr))) }

  async tick() {
    // Nothing is read while the sample data shows.
    if (this.ticking || this.sample) return
    this.ticking = true
    try {
      const now = Date.now()
      const ask = this.looking && now - this.open.at >= OPEN_MS
      if (ask || now - this.localAt >= LOCAL_MS) await this.discover(ask)
      this.reader.pump()
      this.again(await this.reader.stamped(this.rows.map(r => r.pr)))
      if (this.looking) readOld(this.reader, this.rows, now)
    } catch (error) {
      this.log(`tick: ${error?.stack ?? error}`)
    } finally {
      this.ticking = false
    }
  }

  dispose() {
    clearTimeout(this.drawn)
    this.status.dispose()
  }
}

module.exports = { Overview }
