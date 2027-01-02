'use strict'
// What VS Code gives its page: a way to the overview and back, and a memory.

if (matchMedia('(prefers-color-scheme: light)').matches) document.body.classList.add('vscode-light')

const post = message => void fetch('act', { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify(message) }).catch(() => {})
const look = () => post({ do: 'look', looking: !document.hidden })

const acquireVsCodeApi = () => ({
  getState: () => JSON.parse(sessionStorage.getItem('folds') ?? 'null') ?? undefined,
  setState: folds => sessionStorage.setItem('folds', JSON.stringify(folds)),
  postMessage(message) {
    if (message.do !== 'hello') return post(message)
    const events = new EventSource('events')
    events.onopen = look
    events.onmessage = e => {
      const state = JSON.parse(e.data)
      // Nothing yet, right after the start.
      if (state !== null) window.postMessage(state, location.origin)
    }
    document.addEventListener('visibilitychange', look)
  },
})
