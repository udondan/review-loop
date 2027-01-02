'use strict'
// Runs `rlp overview`, which finds the pull requests, keeps them fresh and does
// what the page asks for. Both sides talk in lines of JSON; src/overview of
// rlp describes them.

const { spawn } = require('node:child_process')
const { createInterface } = require('node:readline')

// How long to wait before rlp is started again after it ended.
const AGAIN_MS = 10_000

class Core {
  /**
   * `command`: gives the program and its arguments; `started`: called after
   * each start, to tell what the window is; `told`: takes each line that rlp
   * wrote; `failed`: takes why it does not run; `log`: takes a line.
   */
  constructor({ command, started, told, failed, log, again = AGAIN_MS }) {
    Object.assign(this, { command, started, told, failed, log, again })
    this.child = null
  }

  start() {
    const { program, args, cwd } = this.command()
    const child = spawn(program, args, { cwd, stdio: 'pipe' })
    this.child = child
    let said = ''
    // Lines of a child that was replaced meanwhile count no more.
    const isOwn = () => this.child === child
    createInterface({ input: child.stdout }).on('line', line => { if (isOwn()) this.take(line) })
    createInterface({ input: child.stderr }).on('line', line => {
      this.log(line)
      if (line.trim() !== '' && !/^rlp: warning:/.test(line)) said ||= line.trim()
    })
    // It may end before it read all.
    child.stdin.on('error', () => {})
    child.on('error', error => { said = error.message })
    child.on('close', code => { if (isOwn()) this.ended(said || `it ended with ${code}`) })
    this.started()
  }

  take(line) {
    try {
      this.told(JSON.parse(line))
    } catch (error) { this.log(`can't take what rlp wrote: ${error.message}`) }
  }

  ended(why) {
    this.child = null
    this.log(`rlp overview does not run: ${why}`)
    this.failed(why)
    this.timer = setTimeout(() => this.start(), this.again)
  }

  /** Tells rlp something; false if it does not run. */
  say(message) {
    if (this.child === null) return false
    this.child.stdin.write(`${JSON.stringify(message)}\n`)
    return true
  }

  stop() {
    clearTimeout(this.timer)
    const child = this.child
    this.child = null
    // The end of its input ends it.
    child?.stdin.end()
  }

  restart() {
    this.stop()
    this.start()
  }
}

module.exports = { Core }
