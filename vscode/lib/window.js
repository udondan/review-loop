'use strict'
// Which pull requests belong to a window: pure functions from what gh, rlp
// and Claude Code say. Nothing in here runs a program or reads a file.

const path = require('node:path')

/**
 * The open pull request of a worktree. A branch matches by its name and the
 * owner it is pushed to, so a fork's branch of the same name does not; without
 * a known push remote, any remote's owner will do. A detached head matches by
 * its commit.
 */
function prOfTree(tree, { remotes, push, prs }) {
  if (tree.branch === null) return prs.find(p => p.headRefOid === tree.head) ?? null
  const to = remotes[push[tree.branch]]
  const owners = (to ? [to] : Object.values(remotes)).map(r => r.split('/')[0])
  return prs.find(p =>
    p.headRefName === tree.branch && owners.includes((p.headRepositoryOwner?.login ?? '').toLowerCase())) ?? null
}

const DAY_MS = 24 * 3_600_000
const PR = /^[\w.-]+\/[\w.-]+#\d+$/

/** The lines of `rlp --json recent`; one that can't be read is left out. */
function parseUses(text) {
  return text.split('\n').flatMap(line => {
    try {
      const { pr, directory, session, at } = JSON.parse(line)
      return PR.test(pr) && typeof directory === 'string' ? [{ pr, directory, session: session ?? null, at: Date.parse(at) }] : []
    } catch { return [] }
  })
}

/**
 * The session of a use. Claude Code tells which of its sessions run
 * (`running`, by their IDs; null where it does not); of another agent, one
 * that worked within a day counts as running.
 */
function sessionOf({ session, directory, at }, running, now) {
  const { agent, id } = session
  const found = agent === 'claude' ? running?.get(id) : undefined
  if (found) return { ...found, agent, running: true }
  const told = agent === 'claude' && running !== null
  return { id, agent, name: null, cwd: directory, running: !told && now - at < DAY_MS }
}

function inside(folder, dir) {
  const rel = path.relative(folder, dir)
  return rel === '' || (!rel.startsWith('..') && !path.isAbsolute(rel))
}

/** The worktree a folder is in: the innermost, as worktrees may lie in the main checkout. */
function treeOf(trees, dir) {
  return trees.filter(t => inside(t.path, dir)).sort((a, b) => b.path.length - a.path.length)[0] ?? null
}

/** The rows of a window by their pull request, whatever the case of its name. */
class Rows {
  constructor() { this.all = new Map() }

  // `cwd`: where rlp runs for it, as its settings may differ by worktree: in
  // the first of these directories that still exists.
  at(pr, root) {
    const key = pr.toLowerCase()
    if (!this.all.has(key)) this.all.set(key, { pr, title: null, branch: null, cwd: [root], open: false, live: false, trees: [], sessions: [] })
    return this.all.get(key)
  }
}

/** The pull request of each worktree. */
function addTrees(rows, repos) {
  for (const repo of repos) {
    for (const tree of repo.trees.filter(t => !t.gone)) {
      const found = prOfTree(tree, repo)
      if (!found) continue
      const row = rows.at(found.pr, repo.root)
      row.trees.push(tree)
      row.cwd = [row.trees[0].path, repo.root]
    }
  }
}

/** The pull requests rlp worked on in a worktree of the window, or of one of its repositories. */
function addUses(rows, repos, { uses, running, now }) {
  const trees = repos.flatMap(r => r.trees)
  for (const use of uses) {
    const session = use.session && sessionOf(use, running, now)
    const tree = treeOf(trees, session?.cwd ?? use.directory)
    const own = repos.find(r => Object.values(r.remotes).includes(use.pr.split('#')[0].toLowerCase()))
    if (!own && tree === null) continue
    const row = rows.at(use.pr, own?.root ?? repos.find(r => r.trees.includes(tree)).root)
    row.live ||= session ? session.running : now - use.at < DAY_MS
    if (session && !row.sessions.some(s => s.id === session.id)) row.sessions.push({ ...session, tree })
  }
}

/** A Claude session in the worktree of a pull request works on it, also before it calls rlp. */
function addRunning(rows, repos, running) {
  const trees = repos.flatMap(r => r.trees)
  for (const session of running?.values() ?? []) {
    const tree = treeOf(trees, session.cwd)
    for (const row of rows.all.values()) {
      if (!row.trees.includes(tree) || row.sessions.some(s => s.id === session.id)) continue
      row.sessions.push({ ...session, agent: 'claude', running: true, tree })
      row.live = true
    }
  }
}

/**
 * The pull requests of the window, one each, however many worktrees and
 * sessions use it. `repos`: { root, trees, remotes, push, prs }; `work`:
 * { uses, running, now }, from parseUses and the running Claude sessions.
 */
function joined(repos, work) {
  const rows = new Rows()
  addTrees(rows, repos)
  addUses(rows, repos, work)
  addRunning(rows, repos, work.running)
  const known = new Map(repos.flatMap(r => r.prs).map(p => [p.pr.toLowerCase(), p]))
  for (const [key, row] of rows.all) {
    const open = known.get(key)
    if (open) Object.assign(row, { title: open.title, branch: open.headRefName, open: true })
  }
  return [...rows.all.values()]
}

module.exports = { parseUses, prOfTree, treeOf, inside, joined }
