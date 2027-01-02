'use strict'
// What git says of a checkout.

/** The worktrees of `git worktree list --porcelain`; `gone` if the folder was removed. */
function parseWorktrees(text) {
  return text.split(/\n\n+/).filter(b => b.trim() !== '').map(block => {
    const tree = { path: '', head: null, branch: null, bare: false, gone: false }
    for (const line of block.split('\n')) {
      const at = line.indexOf(' ')
      const key = at < 0 ? line : line.slice(0, at)
      const value = at < 0 ? '' : line.slice(at + 1)
      if (key === 'worktree') tree.path = value
      if (key === 'HEAD') tree.head = value
      if (key === 'branch') tree.branch = value.replace(/^refs\/heads\//, '')
      if (key === 'bare') tree.bare = true
      if (key === 'prunable') tree.gone = true
    }
    return tree
  }).filter(t => !t.bare)
}

/** The GitHub repositories of `git remote -v`, by remote: { origin: 'owner/repo' }. */
function parseRemotes(text) {
  const found = {}
  for (const line of text.split('\n')) {
    const [name, url = ''] = line.split(/\s+/)
    const m = /(?:^|@|\/\/)github\.com[/:]([^/:]+)\/([^/]+?)(?:\.git)?\/?$/i.exec(url)
    if (m) found[name] ??= `${m[1]}/${m[2]}`.toLowerCase()
  }
  return found
}

/** The remote each branch pushes to, from `for-each-ref` with a tab between. */
function parsePushRemotes(text) {
  return Object.fromEntries(text.split('\n').map(l => l.split('\t')).filter(([b, r]) => b && r))
}

module.exports = { parseWorktrees, parseRemotes, parsePushRemotes }
