import type { EngineInterface } from 'claude-code'

type Elements = ReturnType<EngineInterface['ui']['resolve']>

/** How wide the button that removes a pull request is, in columns. */
export const removeWidth = (app: boolean) => (app ? 4 : 1)

// A button of an app that is a sign without a frame. VS Code underlines such
// a button unless a column has another, so a hidden one stands beside it.
export function drawSign({ Box, Button }: Elements, key: string, sign: string, press: () => unknown, lower = 0) {
  return (
    <Box flexDirection="column" alignItems="center" paddingTop={lower}>
      <Button key={key} plain label={sign} onPress={press} />
      <Box display="none">
        <Button key={`hidden:${key}`} plain label={sign} onPress={press} />
      </Box>
    </Box>
  )
}

// The button that removes an ended pull request from the band and the pane: a
// red sign without a frame. Apps give the text of a button their own color,
// so there the sign brings its own.
export function drawRemove(el: Elements, pr: string, app: boolean, remove: (pr: string) => unknown, lower = 0) {
  const { Button, Text } = el
  const press = () => remove(pr)
  if (app) return drawSign(el, `remove:${pr}`, '❌', press, lower)

  return (
    <Button key={`remove:${pr}`} plain onPress={press}>
      <Text color="error">✕</Text>
    </Button>
  )
}
