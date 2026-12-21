// How high a line of the band is, in lines: off the terminal a button is
// taller than a line of text, and every cell of a line takes its height, so
// the cells of the columns stay in line.
export function rowHeight(surface: string | undefined): number {
  return surface === undefined || surface === 'terminal' ? 1 : 1.6
}

/** Where the pane is drawn, and how many columns it has. */
export type Room = { surface?: string; columns: number }

// The props of a Box of a fixed height with its content in the middle. A
// button in a row stays at the top there, whatever `alignItems` says, so the
// Box is a column. VS Code draws the buttons of a pane flatter once its content
// no longer fits, except in such a Box, so without it the pane would jump.
export function centered(height: number) {
  return { height, flexDirection: 'column', justifyContent: 'center' } as const
}
