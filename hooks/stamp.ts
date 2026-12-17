import type { EngineInterface } from 'claude-code'

import type { View } from '../types'
import { shown } from './view'

// The time of each stamp file when it was last looked at.
const seen = new Map<string, number>()

// Whether rlp kept or forgot a part of a pull request the band shows since
// the last look: its stamp file has another time, or is gone. A stamp seen
// first counts as no change, as the refresh that told of it read what it
// stamps.
export async function stamped($: EngineInterface, v: View): Promise<boolean> {
  let changed = false
  for (const pr of shown(v)) {
    const file = v.entries[pr]?.ready?.stamp
    if (file === undefined) continue
    const time = await $.fs.stat(file).then(
      found => found.mtimeMs,
      () => 0,
    )
    const before = seen.get(file)
    seen.set(file, time)
    if (before !== undefined && before !== time) changed = true
  }

  return changed
}
