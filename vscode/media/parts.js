'use strict'
// What the scripts of the page share, and the elements they build it from.

const api = acquireVsCodeApi()
// What the overview shows now, as it sent it.
let data = null
// The button to focus once the page is drawn anew.
let focusNext = null
// What the user unfolded.
const folds = { off: false, legend: false, ...api.getState?.() }

// Text only goes in as text, never as HTML: titles and paths come from GitHub.
function el(tag, cls, text, tip) {
  const e = document.createElement(tag)
  e.className = cls
  if (text != null) e.textContent = text
  if (tip) e.title = tip
  return e
}
function button(cls, tip, message, ...children) {
  const b = el('button', cls, null, tip)
  b.append(...children)
  b.dataset.key = JSON.stringify(message)
  b.onclick = e => {
    e.stopPropagation()
    api.postMessage(message)
  }
  return b
}
// Cut at the start, so the file and line stay; bdi keeps the order of the characters.
function cutStart(text) {
  const e = el('span', 'text')
  e.append(el('bdi', '', text))
  return e
}

// A button that unfolds something; `redraw` draws the page anew.
function fold(name, label, redraw) {
  const b = el('button', 'link', `${folds[name] ? '▾' : '▸'} ${label}`)
  b.dataset.key = `fold:${name}`
  b.setAttribute('aria-expanded', String(folds[name]))
  b.onclick = () => {
    folds[name] = !folds[name]
    api.setState?.(folds)
    redraw()
  }
  return b
}
