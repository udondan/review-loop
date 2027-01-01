import type { EngineInterface } from 'claude-code'

type Elements = ReturnType<EngineInterface['ui']['resolve']>

/** How wide the button that removes a pull request is, in columns. */
export const removeWidth = (app: boolean) => (app ? 3 : 1)

// A button of an app that is a sign without a frame. VS Code underlines such
// a button unless a column has another, so a hidden one stands beside it.
export function drawSign({ Box, Button }: Elements, key: string, sign: string, press: () => unknown) {
  return (
    <Box flexDirection="column" alignItems="center">
      <Button key={key} plain label={sign} onPress={press} />
      <Box display="none">
        <Button key={`hidden:${key}`} plain label={sign} onPress={press} />
      </Box>
    </Box>
  )
}

// The button that removes an ended pull request from the band and the pane: a
// sign without a frame, in no color of a state, since red would read as failed.
// Apps give the text of a button their own color.
export function drawRemove(el: Elements, pr: string, app: boolean, remove: (pr: string) => unknown) {
  const { Button, Text } = el
  const press = () => remove(pr)
  if (app) return drawSign(el, `remove:${pr}`, '✕', press)

  return (
    <Button key={`remove:${pr}`} plain onPress={press}>
      <Text color="subtle">✕</Text>
    </Button>
  )
}
