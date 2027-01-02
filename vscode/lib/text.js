'use strict'
// What rlp says beside its JSON.

/** The versions of the extension and of rlp; `differ` if they are not the same or rlp does not run. */
function versions(own, rlp) {
  const core = v => /^\d+\.\d+\.\d+/.exec(v)?.[0] ?? v
  return { text: `extension ${own} · rlp ${rlp ?? (rlp === null ? '?' : '…')}`, differ: rlp === null || (rlp !== undefined && core(rlp) !== core(own)) }
}

/** When GitHub answers again, in ms, if an error of rlp tells of a rate limit. */
function limitOf(error) {
  const time = Date.parse(/the limit resets at (\S+)/.exec(error ?? '')?.[1] ?? '')
  return Number.isNaN(time) ? null : time
}

module.exports = { limitOf, versions }
