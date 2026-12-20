import type { EngineInterface } from 'claude-code'

import type { View } from '../types'
import { active } from './view'

// The time of each stamp file when it was last looked at.
const seen = new Map<string, number>()

// The open pull requests the band shows of which rlp kept or forgot a part since
// the last look: the stamp file has another time, or is gone. A stamp seen
// first counts as a change too, as rlp may have kept something since the
// refresh that told of it.
export async function stamped($: EngineInterface, v: View): Promise<string[]> {
  const changed: string[] = []
  for (const pr of active(v)) {
    const file = v.entries[pr]?.ready?.stamp
    if (file === undefined) continue
    const time = await $.fs.stat(file).then(
      found => found.mtimeMs,
      () => 0,
    )
    const before = seen.get(file)
    seen.set(file, time)
    if (before !== time) changed.push(pr)
  }

  return changed
}
