import type { EngineInterface } from 'claude-code'

/** Opens the page at an address in the browser. */
export type Browse = (address: string) => unknown

// What opens a page in the browser of the person, by operating system.
const OPENERS: Record<string, string[]> = {
  macos: ['open'],
  linux: ['xdg-open'],
  windows: ['rundll32', 'url.dll,FileProtocolHandler'],
  wsl: ['rundll32.exe', 'url.dll,FileProtocolHandler'],
}

// The surfaces on the machine of the session, unless it is a remote one.
const LOCAL = ['terminal', 'vscode', 'desktop']

/**
 * What opens a page in the browser of the person who looks at `surface`, or
 * null where a program of the session can't reach it: on another machine, or
 * without a screen, as in a container.
 */
export async function openerFor($: EngineInterface, surface: string): Promise<string[] | null> {
  if (!LOCAL.includes(surface)) return null
  const { platform, isHosted, isWorkspaceRemote } = await $.session.info()
  if (isHosted || isWorkspaceRemote || (await $.env.get('SSH_CONNECTION'))) return null
  if (platform === 'linux' && !(await $.env.get('DISPLAY')) && !(await $.env.get('WAYLAND_DISPLAY'))) return null

  return OPENERS[platform ?? 'unknown'] ?? null
}

/** Opens a page in the browser, or shows its address if that fails. */
export async function browse($: EngineInterface, opener: string[], address: string): Promise<void> {
  const done = await $.process.run([...opener, address]).catch(() => null)
  if (done === null || done.exitCode !== 0) $.ui.toast(address)
}
