'use strict'
// Switches bots with rlp: for a pull request with its labels, so the gate
// waits for the same bots, and without one for the checkout.

const { run } = require('./discover')
const { botGroups, switchArgs, flipped } = require('./details')

class Bots {
  /** `view`: the overview, which tells the lists and shows the outcome. */
  constructor(view) {
    this.view = view
    // The bot a press switches right now, and why the last switch failed.
    this.busy = null
    this.failed = null
    // The bots of the checkout, shown while there is no pull request.
    this.plain = null
  }

  list(pr) { return pr === null ? this.plain : this.view.entries.get(pr)?.list }

  /** Reads the bots of the checkout, from the configuration alone. Several repositories may each have their own. */
  async readPlain() {
    const { repos, rlp } = this.view
    const got = repos.length === 1 ? await run(rlp, ['--json', 'bots'], repos[0].root) : null
    try { this.plain = got?.code === 0 ? JSON.parse(got.stdout) : null } catch { this.plain = null }
    this.view.draw()
  }

  /** What the page shows of the bots of the checkout. */
  checkout() { return this.plain && { ...botGroups(this.plain), error: null, sum: '' } }

  async toggle(pr, name) {
    const list = this.list(pr)
    const bot = list?.bots.find(b => b.bot === name)
    // One switch at a time; the pressed bot says so until it is done.
    if (!bot || this.busy !== null || this.view.entries.get(pr)?.ready?.closed) return
    const verb = bot.active === 'off' ? 'on' : 'off'
    if (this.view.sample) return this.view.putSample(pr, { list: flipped(list, name, verb) })
    const args = pr === null ? switchArgs(bot, list, verb) : [verb, name, '--pr', pr]
    await this.write(pr, args, name)
    if (this.failed !== null) return
    if (pr === null) return this.readPlain()
    this.view.reader.put(pr, { list: flipped(list, name, verb) })
    this.view.again([pr])
  }

  /** Removes the choice of the checkout, so the configuration counts again. */
  async reset(pr) {
    const list = this.list(pr)
    if (list?.source !== 'local' || this.busy !== null) return
    if (this.view.sample) return this.view.putSample(pr, { list: { ...list, source: 'user' } })
    await this.write(pr, ['reset', '--local'], '')
    if (this.failed !== null) return
    if (pr === null) return this.readPlain()
    // The choice counted for all pull requests of the checkout.
    this.view.again(this.view.rows.map(r => r.pr))
  }

  async write(pr, args, name) {
    this.busy = { pr, bot: name }
    this.failed = null
    this.view.send()
    const cwd = pr === null ? this.view.repos[0]?.root : this.view.rows.find(r => r.pr === pr)?.cwd
    const got = await run(this.view.rlp, ['bots', ...args], cwd, 60_000)
    this.view.log(`rlp bots ${args.join(' ')}: ${got.code}`)
    const lines = got.stderr.split('\n').map(l => l.trim()).filter(Boolean)
    this.failed = got.code === 0 ? null : lines.find(l => /^(?:error|rlp):/i.test(l)) ?? lines.at(-1) ?? 'rlp did not run'
    this.busy = null
    this.view.send()
  }
}

module.exports = { Bots }
