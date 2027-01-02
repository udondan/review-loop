'use strict'
// Which pull requests to read when, so what shows is fresh and GitHub is
// asked as little as possible.

const { isFinal } = require('./details')
const { FRESH_S } = require('./read')

// A little over FRESH_S, so what was read last is old enough to be read anew.
const STALE_MS = (FRESH_S + 10) * 1_000

/** Takes what was known of each before, and reads those not read yet. */
function readNew(reader, rows) {
  for (const { pr, cwd } of rows) {
    const first = !reader.entries.has(pr) && !reader.busy(pr)
    reader.recall(pr)
    if (first && !isFinal(reader.entries.get(pr))) reader.want(pr, cwd)
  }
}

/** Reads the details of all, once every card has its state, so a click shows them at once. */
function readDetails(reader, rows) {
  const isMissing = e => (e.report === undefined && !e.reportError) || (e.list === undefined && !e.listError)
  for (const { pr, cwd } of rows) {
    const entry = reader.entries.get(pr)
    if (entry?.ready && isMissing(entry)) reader.want(pr, cwd, { detail: true })
  }
}

/** Reads pull requests from what rlp keeps, after a part of them changed. */
function readAgain(reader, rows) {
  for (const { pr, cwd } of rows) if (!isFinal(reader.entries.get(pr))) reader.want(pr, cwd, { detail: true })
}

/**
 * Reads what is old from GitHub: all pull requests are in sight at once. Also
 * closed ones, which may be open again, and merged ones with a running check.
 */
function readOld(reader, rows, now) {
  for (const { pr, cwd } of rows) {
    const entry = reader.entries.get(pr)
    if (entry === undefined || isFinal(entry) || now - (entry.fresh ?? 0) < STALE_MS) continue
    // Also when the read fails, the next one waits its time.
    entry.fresh = now
    reader.want(pr, cwd, { detail: true, maxAge: FRESH_S })
  }
}

module.exports = { readAgain, readDetails, readNew, readOld }
