import type { EngineInterface } from 'claude-code'

// Opens a pull request in the overview of the window the session runs in: in
// the extension for VS Code, where one is active there, or in cmux. Each window's extension notes the ID
// of its process in a folder, and takes what a file beside that note asks for.

/** The folder, below the home directory; the extension has the same one. */
const FOLDER = '.cache/review-loop/vscode'

// How long the extension has to take a request. It looks as soon as the file
// is there; a note left behind by a window that crashed answers never.
const WAIT_MS = 50
const WAITS = 20

/**
 * The processes above the program that printed `text`: its own ID, then the ID
 * and the parent of every process. The window of VS Code is the parent of the
 * session.
 */
export function above(text: string): number[] {
  const [own, ...lines] = text.trim().split('\n')
  const parents = new Map(lines.map(line => line.trim().split(/\s+/).map(Number) as [number, number]))
  const found: number[] = []
  for (let pid = parents.get(Number(own)); pid !== undefined && pid > 1 && !found.includes(pid); pid = parents.get(pid)) {
    found.push(pid)
  }

  return found
}

// The note of the extension in the window of the session, without its ending.
async function windowOf($: EngineInterface): Promise<string | null> {
  const home = await $.env.get('HOME')
  if (!home) return null
  const ran = await $.process.run(['sh', '-c', 'echo $$; ps -axo pid=,ppid='])
  for (const pid of above(ran.stdout)) {
    const note = `${home}/${FOLDER}/${pid}`
    if (await $.fs.exists(`${note}.json`)) return note
  }

  return null
}

// Whether the overview opens where it can, instead of the pane.
let wanted = true

/** Takes the option `pane`: `claude` for always the pane. */
export function prefer(option: unknown): void {
  wanted = option !== 'claude'
}

async function ask($: EngineInterface, pr: string | null): Promise<boolean> {
  if (!wanted || !(await $.session.surfaces()).includes('vscode')) return false
  const note = await windowOf($)
  if (note === null) return false
  const request = `${note}.open`
  await $.fs.write(request, JSON.stringify({ pr }))
  for (let i = 0; i < WAITS; i++) {
    await $.clock.sleep(WAIT_MS)
    if (!(await $.fs.exists(request))) return true
  }
  await $.fs.remove(request)

  return false
}

// How long the overview may take to start in cmux and to find the pull request.
const OPEN_MS = 20_000

// In a terminal of cmux, rlp shows it in the Dock of the window.
async function askCmux($: EngineInterface, pr: string | null): Promise<boolean> {
  if (!wanted || !(await $.session.surfaces()).includes('terminal')) return false
  if (!(await $.env.get('CMUX_WORKSPACE_ID'))) return false
  const ran = await $.process.run(['rlp', 'open', ...(pr === null ? [] : [pr])], { timeoutMs: OPEN_MS })

  return ran.exitCode === 0
}

/**
 * Shows `pr`, or what it showed last, in the overview of this window, or
 * opens the `pane` where there is none or it can't show it.
 */
export async function openIn($: EngineInterface, pr: string | null, pane: () => Promise<void>): Promise<void> {
  if (await ask($, pr).catch(() => false)) return
  if (!(await askCmux($, pr).catch(() => false))) await pane()
}
