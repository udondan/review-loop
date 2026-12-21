import type { EngineInterface, RenderChildren } from 'claude-code'

import type { View } from '../types'

import { clip, width } from './clip'
import { centered, rowHeight } from './layout'
import type { Room } from './layout'
import { short, url } from './pr'
import { isEnded, paneShows, shown } from './view'

type Elements = ReturnType<EngineInterface['ui']['resolve']>

/** What a press in the list does. */
type ListActions = {
  select: (pr: string) => unknown
  /** Removes a merged or closed pull request from the band and the pane. */
  remove: (pr: string) => unknown
}

// What a button takes beside its label, in columns: `[ ` and ` ]`, or the
// padding of an app's button; and what one with a single sign takes.
const TERMINAL = { chrome: 4, sign: 5 }
const APP = { chrome: 3, sign: 4 }

// How high a frame is that is drawn as a Box in an app, so it is as high as
// the button of one line beside it.
const FRAME = 0.83

// A pull request in the list of the pane: its number, whether it was merged
// or closed, and as much of its title as fits into `columns`.
function named(v: View, pr: string, columns: number, app: boolean): string {
  const name = short(pr, v.repos)
  const ready = v.entries[pr]?.ready
  const lead = ready?.closed === true ? `${name} ${ready.merged === true ? 'merged' : 'closed'} ·` : name
  const title = clip(ready?.title ?? '', columns - lead.length - 1, app)

  return title === '' ? lead.replace(/ ·$/, '') : `${lead} ${title}`
}

// A label filled up with spaces that no surface folds, so its button is as
// wide as its line: a button has no width of its own to set. In a terminal
// that is exact; in an app, where a space is narrower than a digit, it is
// more than enough, and the Box around the button cuts the rest.
function filled(label: string, columns: number, app: boolean): string {
  return label + '\u00a0'.repeat(Math.max(0, app ? columns * 3 : columns - width(label)))
}

// A button as wide as the room there is, for an app: the Box draws the frame
// and cuts what is inside, a little wider and higher than itself, so the frame
// of the button is gone and the line ends as it begins.
function framed({ Box }: Elements, button: RenderChildren) {
  return (
    <Box
      borderStyle="round"
      height={FRAME}
      flexWrap="nowrap"
      alignItems="center"
      justifyContent="center"
      overflow="hidden"
    >
      <Box flexShrink={0} width="101%" height={1} flexDirection="column" justifyContent="center" overflow="hidden">
        {button}
      </Box>
    </Box>
  )
}

// The pull requests of the pane, each a button with its title in a line of
// its own, all of one width, then a link to its page and, for an ended one,
// a button that removes it. The lines do not wrap, and what follows the
// button never shrinks, so it stays beside its own pull request; an open one
// keeps an empty place for the button that removes it.
export function drawList(el: Elements, v: View, act: ListActions, room: Room) {
  const { Box, Button, Link, Text } = el
  const pr = paneShows(v)
  const prs = shown(v)
  const app = rowHeight(room.surface) > 1
  const height = rowHeight(room.surface)
  const removable = prs.some(one => isEnded(v, one))
  const { chrome, sign } = app ? APP : TERMINAL
  const wide = Math.max(0, room.columns - chrome - (sign + 1) * (removable ? 2 : 1))
  const button = (other: string) => (
    <Button
      key={`pr:${other}`}
      label={filled(named(v, other, wide, app), wide, app)}
      variant={other === pr ? 'primary' : 'secondary'}
      dimColor={other !== pr}
      onPress={() => act.select(other)}
    />
  )

  return (
    <Box flexDirection="column">
      {prs.map(other => (
        <Box key={`line:${other}`} flexDirection="row" flexWrap="nowrap" gap={1} height={height}>
          <Box {...centered(height)} flexGrow={1} flexShrink={1} minWidth={0} overflow="hidden">
            {app ? framed(el, button(other)) : button(other)}
          </Box>
          <Box {...centered(height)} flexShrink={0} width={sign}>
            {app ? (
              <Box
                borderStyle="round"
                height={FRAME}
                flexDirection="column"
                alignItems="center"
                justifyContent="center"
              >
                <Box flexShrink={0} height={1}>
                  <Text>
                    <Link href={url(other)}>{'\u00a0↗\u00a0'}</Link>
                  </Text>
                </Box>
              </Box>
            ) : (
              <Text>
                <Link href={url(other)}>[ ↗ ]</Link>
              </Text>
            )}
          </Box>
          {removable && (
            <Box {...centered(height)} flexShrink={0} width={sign}>
              {isEnded(v, other) && (
                <Button key={`remove:${other}`} label="✕" dimColor onPress={() => act.remove(other)} />
              )}
            </Box>
          )}
        </Box>
      ))}
    </Box>
  )
}
