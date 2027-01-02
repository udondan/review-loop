'use strict'
// The open pull requests of the repositories, as GitHub listed them last. They
// outlast a reload, so the overview shows them before GitHub answers.

const { readOpen } = require('./discover')

const reposOf = repo => [...new Set(Object.values(repo.remotes))]

class OpenLists {
  constructor(memory, log) {
    Object.assign(this, { memory, log })
    this.lists = new Map(Object.entries(memory.get('open', {})))
    // When they were last read.
    this.at = 0
  }

  async read(repos) {
    const names = [...new Set(repos.flatMap(reposOf))]
    await Promise.all(names.map(async name => {
      const open = await readOpen(name, repos[0].root)
      this.log(`gh pr list ${name}: ${open === null ? 'failed' : open.length}`)
      // A failed look keeps what was known.
      if (open !== null) this.lists.set(name, open)
    }))
    this.at = Date.now()
    void this.memory.update('open', Object.fromEntries(this.lists))
  }

  /** Gives each repository its open pull requests. */
  fill(repos) {
    for (const repo of repos) repo.prs = reposOf(repo).flatMap(name => this.lists.get(name) ?? [])
  }
}

module.exports = { OpenLists }
